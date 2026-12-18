//! Desktop-only SSH profiles. The public CLI continues to use its local socket.
use super::{system, Target};
use std::path::Path;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Profile {
    ssh: String,
    socket: String,
}

fn valid_name(name: &str) -> bool {
    name.as_bytes()
        .first()
        .is_some_and(u8::is_ascii_alphanumeric)
        && name.len() <= 100
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

pub fn list(config: &Path) -> Result<Vec<String>, String> {
    let entries = match std::fs::read_dir(config.join("profiles")) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("Cannot list SSH profiles: {e}")),
    };
    let mut names = Vec::new();
    for entry in entries {
        let path = entry.map_err(|e| e.to_string())?.path();
        if path.extension().is_some_and(|ext| ext == "yaml") && path.is_file() {
            if let Some(name) = path
                .file_stem()
                .and_then(|s| s.to_str())
                .filter(|s| valid_name(s))
            {
                names.push(name.to_owned());
            }
        }
    }
    names.sort();
    Ok(names)
}

impl Profile {
    fn load(config: &Path, name: &str) -> Result<Self, String> {
        if !valid_name(name) {
            return Err("Invalid SSH profile name".into());
        }
        let path = config.join("profiles").join(format!("{name}.yaml"));
        let yaml = std::fs::read_to_string(&path)
            .map_err(|e| format!("Cannot read SSH profile {}: {e}", path.display()))?;
        let profile: Self = serde_yaml_ng::from_str(&yaml)
            .map_err(|e| format!("Invalid SSH profile {}: {e}", path.display()))?;
        profile.validate()?;
        Ok(profile)
    }

    fn validate(&self) -> Result<(), String> {
        // Accept an OpenSSH alias or user@host, never flags or shell fragments.
        if self.ssh.len() > 255
            || !self.ssh.split_once('@').map_or_else(
                || valid_name(&self.ssh),
                |(user, host)| valid_name(user) && valid_name(host),
            )
        {
            return Err("Expected an SSH host alias or user@host".into());
        }
        // OpenSSH also parses TCP forwarding specifications after -L.
        if !self.socket.starts_with('/')
            || self.socket.len() < 2
            || self.socket.len() >= 108
            || !self
                .socket
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"/._-".contains(&b))
        {
            return Err("Expected an absolute remote Unix socket path".into());
        }
        Ok(())
    }
}

pub struct Tunnel {
    child: Option<Box<dyn system::ProcessChild>>,
    path: std::path::PathBuf,
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        // Stop our dedicated process group before removing its private socket.
        drop(self.child.take());
        let _ = std::fs::remove_file(&self.path);
    }
}

#[cfg(unix)]
pub fn open(
    services: &system::SystemServices,
    config: &Path,
    name: &str,
) -> Result<(Target, Tunnel), String> {
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
    let profile = Profile::load(config, name)?;
    // Reuse the platform's verified private runtime directory and short socket names.
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let endpoint = services
        .paths
        .control_endpoint(&config.join(format!(".ssh-{}-{nonce}", std::process::id())))?;
    let local = endpoint.address()?;
    if local.contains([':', '%', '\\']) || std::fs::symlink_metadata(local).is_ok() {
        return Err("Cannot allocate a fresh SSH socket".into());
    }
    let mut args: Vec<String> = [
        "-N",
        "-T",
        "-S",
        "none",
        "-oBatchMode=yes",
        "-oStrictHostKeyChecking=yes",
        "-oControlMaster=no",
        "-oForkAfterAuthentication=no",
        "-oExitOnForwardFailure=yes",
        "-oStreamLocalBindUnlink=no",
        "-oForwardAgent=no",
        "-oForwardX11=no",
        "-oConnectTimeout=10",
        "-oServerAliveInterval=15",
        "-oServerAliveCountMax=3",
        "-L",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    args.push(format!("{local}:{}", profile.socket));
    args.push(profile.ssh);
    let resources = services
        .processes
        .spawn(
            system::ProcessLaunch {
                executable: "ssh".into(),
                args,
                ..Default::default()
            },
            system::ProcessMode::Tunnel,
        )
        .map_err(|e| format!("Cannot start OpenSSH: {e}"))?;
    let mut tunnel = Tunnel {
        child: Some(resources.child),
        path: local.into(),
    };
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(status) = tunnel.child.as_mut().unwrap().try_wait()? {
            return Err(format!("SSH profile {name} failed ({status}). Check the host key and noninteractive SSH authentication."));
        }
        if tunnel.path.try_exists().map_err(|e| e.to_string())? {
            return Ok((Target::Forwarded(endpoint), tunnel));
        }
        if Instant::now() >= deadline {
            return Err(format!("SSH profile {name} timed out"));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(not(unix))]
pub fn open(_: &system::SystemServices, _: &Path, _: &str) -> Result<(Target, Tunnel), String> {
    Err("SSH profiles require Linux or macOS".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restrict_names_hosts_and_forwarding_to_unix_sockets() {
        for name in ["", "..", "-oProxyCommand=x", "../foo", "/a", "foo/bar"] {
            assert!(!valid_name(name));
        }
        let mut p = Profile {
            ssh: "alice@work-box".into(),
            socket: "/run/user/1000/ongleet-a.sock".into(),
        };
        p.validate().unwrap();
        for host in ["-F", "host command", "x@y@z", "x@-V", "host\n", "$(id)"] {
            p.ssh = host.into();
            assert!(p.validate().is_err());
        }
        p.ssh = "work".into();
        for path in ["", "remote.sock", "/x:host:22", "/x%h", "/x\ny", "/a b"] {
            p.socket = path.into();
            assert!(p.validate().is_err());
        }
    }
}
