//! Bounded attachment-to-attachment request routing. Providers remain JavaScript.
use super::commands::SdkError;
use crate::{session::SessionRegistry, AppRegistry};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{mpsc, Arc, Mutex},
    time::{Duration, Instant},
};

type Reply = Result<Value, String>;
struct Pending {
    target: u64,
    attachment: String,
    caller: Option<u64>,
    output: Value,
    sender: mpsc::Sender<Reply>,
    ready: Option<mpsc::Sender<Result<String, String>>>,
}
#[derive(Default)]
pub struct Broker {
    next: u64,
    providers: HashMap<u64, (String, bool, Vec<String>)>,
    pending: HashMap<u64, Pending>,
}
impl Broker {
    fn reserve(
        &mut self,
        target: u64,
        attachment: String,
        caller: Option<u64>,
        output: Value,
    ) -> Result<(u64, mpsc::Receiver<Reply>), String> {
        if self.pending.len() >= 32
            || self.pending.values().filter(|p| p.target == target).count() >= 4
        {
            return Err("Interaction concurrency limit exceeded".into());
        }
        self.next = self
            .next
            .checked_add(1)
            .ok_or("Request ID limit exceeded")?;
        let (sender, receiver) = mpsc::channel();
        self.pending.insert(
            self.next,
            Pending {
                target,
                attachment,
                caller,
                output,
                sender,
                ready: None,
            },
        );
        Ok((self.next, receiver))
    }
    // Preserve only requests waiting for this tab's first provider during attach.
    pub fn begin_attach(&mut self, id: u64) {
        self.providers.remove(&id);
        self.pending.retain(|_, p| {
            if p.target == id && p.ready.is_some() {
                return true;
            }
            if p.target == id || p.caller == Some(id) {
                let _ = p
                    .sender
                    .send(Err("Interaction unavailable: attachment replaced".into()));
                false
            } else {
                true
            }
        });
    }
    fn register(&mut self, id: u64, attachment: String, has_state: bool, actions: Vec<String>) {
        self.providers
            .insert(id, (attachment.clone(), has_state, actions));
        for pending in self.pending.values_mut().filter(|p| p.target == id) {
            if let Some(ready) = pending.ready.take() {
                pending.attachment = attachment.clone();
                let _ = ready.send(Ok(attachment.clone()));
            }
        }
    }
    fn reply(
        &mut self,
        id: u64,
        attachment: &str,
        request_id: u64,
        result: Value,
        error: Option<String>,
    ) -> Result<(), String> {
        let pending = self
            .pending
            .get(&request_id)
            .ok_or("Request unavailable: late or duplicate reply")?;
        if pending.target != id || pending.attachment != attachment {
            return Err("Reply attachment unavailable".into());
        }
        let reply = if let Some(error) = error {
            bounded(&Value::String(error.clone()))
                .map(|_| Value::Null)
                .and(Err(error))
        } else {
            validate(&result, &pending.output).map(|_| result)
        };
        let pending = self.pending.remove(&request_id).unwrap();
        let _ = pending.sender.send(reply);
        Ok(())
    }
    pub fn disconnect(&mut self) {
        self.providers.clear();
        for (_, pending) in self.pending.drain() {
            let _ = pending
                .sender
                .send(Err("Frontend unavailable: disconnected".into()));
        }
    }
    pub fn detach(&mut self, id: u64) {
        self.providers.remove(&id);
        self.pending.retain(|_, p| {
            if p.target == id || p.caller == Some(id) {
                let _ = p
                    .sender
                    .send(Err("Interaction unavailable: attachment detached".into()));
                false
            } else {
                true
            }
        });
    }
}
fn bounded(value: &Value) -> Result<(), String> {
    if serde_json::to_vec(value).map_err(|e| e.to_string())?.len() > 65_536 {
        Err("Interaction exceeds 64 KiB limit".into())
    } else {
        Ok(())
    }
}
fn validate(value: &Value, schema: &Value) -> Result<(), String> {
    bounded(value)?;
    crate::plugins::validate_schema(value, schema).map_err(|e| format!("invalid_arguments: {e}"))
}
fn authorize(registry: &SessionRegistry, caller: Option<(u64, &str)>) -> Result<(), String> {
    if let Some((id, attachment)) = caller {
        if registry
            .runtime
            .sdk_attachments
            .get(&id)
            .map(String::as_str)
            != Some(attachment)
        {
            return Err("Caller attachment unavailable".into());
        }
        let tab = registry.open_plugin_tab(id)?;
        if !registry.plugins.manifest(&tab.kind).is_some_and(|m| {
            m["capabilities"]
                .as_array()
                .is_some_and(|c| c.iter().any(|v| v == "tabs"))
        }) {
            return Err("Required tabs capability unavailable".into());
        }
    }
    Ok(())
}
pub fn execute(
    app: &crate::server::Host,
    shared: &Arc<Mutex<SessionRegistry>>,
    caller: Option<(u64, &str)>,
    id: u64,
    operation: &str,
    args: Value,
) -> Reply {
    let started = Instant::now();
    let (request_id, mut attachment, readiness, receiver, identity) = {
        let mut registry = shared.lock().map_err(|e| e.to_string())?;
        authorize(&registry, caller)?;
        let snapshot = registry.snapshot();
        if operation == "list" {
            validate(
                &args,
                &json!({"type":"object","additionalProperties":false,"properties":{"sessionId":{"type":"integer","minimum":1}}}),
            )?;
            let tabs: Vec<_> = snapshot.sessions.iter().filter(|s| args["sessionId"].as_u64().is_none_or(|id| s.id == id)).flat_map(|s| s.tabs.iter().map(move |t| json!({"id":t.id,"sessionId":s.id,"kind":t.kind,"name":t.name,"isOpen":t.is_open,"agentReceiver":t.config["agentReceiver"] == true,"codexActivity":t.codex_activity,"programStatus":t.program_status}))).collect();
            return Ok(json!({"tabs": tabs}));
        }
        let session = snapshot
            .sessions
            .iter()
            .find(|s| s.tabs.iter().any(|t| t.id == id))
            .ok_or("Tab unavailable")?;
        let tab = session.tabs.iter().find(|t| t.id == id).unwrap();
        let identity = json!({"id":id,"sessionId":session.id,"kind":tab.kind,"name":tab.name});
        let manifest = registry.plugins.manifest(&tab.kind).unwrap_or(Value::Null);
        let descriptor = &manifest["interactions"];
        let provider = registry.runtime.interactions.providers.get(&id);
        let can_wake = tab.is_open
            && tab.kind == "terminal"
            && tab.config["loadOnDemand"] == true
            && registry.plugins.available(&tab.kind, tab.config_version);
        if operation == "capabilities" {
            return Ok(
                json!({"tab":identity,"interactions":descriptor,"available":tab.is_open && (provider.is_some() || can_wake),"stateAvailable":tab.is_open && (provider.is_some_and(|p| p.1) || (can_wake && !descriptor["state"].is_null())),"availableActions":provider.map(|p| p.2.clone()).unwrap_or_else(|| if can_wake { descriptor["actions"].as_object().map(|a| a.keys().cloned().collect()).unwrap_or_default() } else { vec![] })}),
            );
        }
        registry.ensure_tab_available(id)?;
        if !tab.is_open {
            return Err("Tab unavailable: closed".into());
        }
        if descriptor.is_null() || descriptor["version"] != 1 {
            return Err("unsupported_operation: Plugin declares no interactions".into());
        }
        let declaration = if operation == "state" {
            &descriptor["state"]
        } else {
            &descriptor["actions"][operation]
        };
        if declaration.is_null() {
            return Err("unsupported_operation: Operation is not declared".into());
        }
        validate(&args, &declaration["inputSchema"])?;
        if !tab.is_open {
            return Err("Tab unavailable: closed".into());
        }
        #[cfg(feature = "native-vt")]
        if !app.connected() && operation == "state" && tab.kind == "terminal" && caller.is_none() {
            if let Some(terminal) = registry.runtime.terminals.get(&id) {
                if let Some(engine) = terminal.engine.clone() {
                    let status = terminal.status()?;
                    drop(registry);
                    let lines = args["lines"].as_u64().unwrap_or(100).min(500);
                    let state = engine.state(lines as usize, status)?;
                    return Ok(
                        json!({"tab":identity,"state":state,"responseMs":started.elapsed().as_millis()}),
                    );
                }
            }
        }
        if !app.connected() {
            return Err("Desktop client disconnected".into());
        }
        let mut readiness = None;
        let attachment = if let Some(provider) = provider {
            if (operation == "state" && !provider.1)
                || (operation != "state" && !provider.2.iter().any(|a| a == operation))
            {
                return Err("Interaction handler unavailable".into());
            }
            if registry.runtime.sdk_attachments.get(&id) != Some(&provider.0) {
                return Err("Target attachment unavailable".into());
            }
            provider.0.clone()
        } else if can_wake {
            String::new()
        } else {
            return Err("Interaction provider unavailable".into());
        };
        let (request_id, receiver) = registry.runtime.interactions.reserve(
            id,
            attachment.clone(),
            caller.map(|c| c.0),
            declaration["outputSchema"].clone(),
        )?;
        if attachment.is_empty() {
            let (sender, ready) = mpsc::channel();
            registry
                .runtime
                .interactions
                .pending
                .get_mut(&request_id)
                .unwrap()
                .ready = Some(sender);
            readiness = Some(ready);
        }
        (request_id, attachment, readiness, receiver, identity)
    };
    if let Some(readiness) = readiness {
        let wake = app
            .emit("tab-wake", json!({"id":id}))
            .map_err(|e| format!("Frontend unavailable: {e}"))
            .and_then(|_| {
                readiness
                    .recv_timeout(Duration::from_secs(5).saturating_sub(started.elapsed()))
                    .map_err(|_| {
                        "Interaction startup timed out or disconnected; no action was dispatched"
                            .to_string()
                    })?
            });
        match wake {
            Ok(ready) => attachment = ready,
            Err(error) => {
                shared
                    .lock()
                    .map_err(|e| e.to_string())?
                    .runtime
                    .interactions
                    .pending
                    .remove(&request_id);
                return Err(error);
            }
        }
        // Revalidate identity and authorization after startup, before any action is emitted.
        let validation = (|| {
            let registry = shared.lock().map_err(|e| e.to_string())?;
            authorize(&registry, caller)?;
            registry.open_plugin_tab(id)?;
            let provider = registry
                .runtime
                .interactions
                .providers
                .get(&id)
                .ok_or("Interaction provider unavailable")?;
            if provider.0 != attachment
                || registry.runtime.sdk_attachments.get(&id) != Some(&attachment)
                || !registry
                    .runtime
                    .interactions
                    .pending
                    .contains_key(&request_id)
            {
                return Err("Target attachment unavailable".into());
            }
            if (operation == "state" && !provider.1)
                || (operation != "state" && !provider.2.iter().any(|a| a == operation))
            {
                return Err("Interaction handler unavailable".into());
            }
            if started.elapsed() >= Duration::from_secs(5) {
                return Err("Interaction startup timed out; no action was dispatched".into());
            }
            Ok(())
        })();
        if let Err(error) = validation {
            shared
                .lock()
                .map_err(|e| e.to_string())?
                .runtime
                .interactions
                .pending
                .remove(&request_id);
            return Err(error);
        }
    }
    let event = format!("tab-interaction-{id}-{attachment}");
    let sent = app.emit(
        &event,
        json!({"requestId":request_id,"operation":operation,"args":args}),
    );
    let result = if let Err(error) = sent {
        Err(format!("Frontend unavailable: {error}"))
    } else {
        receiver.recv_timeout(Duration::from_secs(5).saturating_sub(started.elapsed())).unwrap_or_else(|e| Err(match e {
            mpsc::RecvTimeoutError::Timeout => "Interaction timed out; an action may have executed. Do not automatically retry.".into(),
            _ => "Interaction unavailable: disconnected".into(),
        }))
    };
    shared
        .lock()
        .map_err(|e| e.to_string())?
        .runtime
        .interactions
        .pending
        .remove(&request_id);
    let _ = app.emit(&event, json!({"cancel":request_id}));
    let result = result.and_then(|value| {
        if operation == "state" {
            validate(&value, &json!({"type":"object","additionalProperties":false,"required":["summary","data","observedAt","stale"],"properties":{"summary":{"type":"string"},"data":{},"observedAt":{"type":["string","null"]},"stale":{"type":"boolean"}}}))?;
        }
        Ok(value)
    });
    result.map(|value| {
        if operation == "state" {
            json!({"tab":identity,"state":value,"responseMs":started.elapsed().as_millis()})
        } else {
            value
        }
    })
}
/// Catch a wake request emitted before the tab host installed its listener.
pub fn sdk_tab_wake_pending(state: &AppRegistry, id: u64) -> Result<bool, SdkError> {
    let registry = state.0.lock().map_err(|e| SdkError::from(e.to_string()))?;
    registry.open_plugin_tab(id).map_err(SdkError::from)?;
    Ok(registry
        .runtime
        .interactions
        .pending
        .values()
        .any(|p| p.target == id && p.ready.is_some()))
}
pub async fn sdk_interaction(
    app: crate::server::Host,
    state: &AppRegistry,
    id: u64,
    attachment: String,
    target: u64,
    operation: String,
    args: Value,
) -> Result<Value, SdkError> {
    let shared = state.0.clone();
    tokio::task::spawn_blocking(move || {
        execute(
            &app,
            &shared,
            Some((id, &attachment)),
            target,
            &operation,
            args,
        )
    })
    .await
    .map_err(|e| SdkError::from(e.to_string()))?
    .map_err(SdkError::from)
}
pub fn sdk_interaction_register(
    state: &AppRegistry,
    id: u64,
    attachment: String,
    enabled: bool,
    has_state: bool,
    actions: Vec<String>,
) -> Result<(), SdkError> {
    let mut registry = state.0.lock().map_err(|e| SdkError::from(e.to_string()))?;
    if registry.runtime.sdk_attachments.get(&id) != Some(&attachment) {
        return Err(SdkError::from("Attachment unavailable".to_string()));
    }
    let tab = registry.open_plugin_tab(id).map_err(SdkError::from)?;
    let manifest = registry.plugins.manifest(&tab.kind).unwrap_or(Value::Null);
    let descriptor = &manifest["interactions"];
    if enabled
        && (descriptor["version"] != 1
            || (has_state && descriptor["state"].is_null())
            || actions.iter().any(|a| {
                a == "state"
                    || a == "capabilities"
                    || a == "list"
                    || descriptor["actions"][a].is_null()
            }))
    {
        return Err(SdkError::from(
            "unsupported_operation: Registration does not match manifest".to_string(),
        ));
    }
    if enabled {
        registry.runtime.interactions.begin_attach(id);
        registry
            .runtime
            .interactions
            .register(id, attachment, has_state, actions);
    } else {
        registry.runtime.interactions.detach(id);
    }
    Ok(())
}
pub fn sdk_interaction_reply(
    state: &AppRegistry,
    id: u64,
    attachment: String,
    request_id: u64,
    result: Value,
    error: Option<String>,
) -> Result<(), SdkError> {
    let mut registry = state.0.lock().map_err(|e| SdkError::from(e.to_string()))?;
    if registry.runtime.sdk_attachments.get(&id) != Some(&attachment) {
        return Err(SdkError::from("Attachment unavailable".to_string()));
    }
    registry
        .runtime
        .interactions
        .reply(id, &attachment, request_id, result, error)
        .map_err(SdkError::from)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn reserve(
        broker: &mut Broker,
        target: u64,
        caller: Option<u64>,
    ) -> (u64, mpsc::Receiver<Reply>) {
        broker
            .reserve(
                target,
                "attachment".into(),
                caller,
                json!({"type":"integer"}),
            )
            .unwrap()
    }
    fn waiting(
        broker: &mut Broker,
        target: u64,
    ) -> (
        u64,
        mpsc::Receiver<Reply>,
        mpsc::Receiver<Result<String, String>>,
    ) {
        let (id, result) = broker
            .reserve(target, String::new(), Some(7), json!({"type":"integer"}))
            .unwrap();
        let (send, ready) = mpsc::channel();
        broker.pending.get_mut(&id).unwrap().ready = Some(send);
        (id, result, ready)
    }
    #[test]
    fn concurrent_wake_requests_share_registration_and_bind_the_new_attachment() {
        let mut broker = Broker::default();
        let (one, first, ready_one) = waiting(&mut broker, 42);
        let (two, second, ready_two) = waiting(&mut broker, 42);
        broker.begin_attach(42);
        assert!(ready_one.try_recv().is_err());
        broker.register(42, "new".into(), true, vec!["send-text".into()]);
        assert_eq!(ready_one.recv().unwrap().unwrap(), "new");
        assert_eq!(ready_two.recv().unwrap().unwrap(), "new");
        assert!(broker.reply(42, "old", one, json!(1), None).is_err());
        broker.reply(42, "new", one, json!(1), None).unwrap();
        broker.reply(42, "new", two, json!(2), None).unwrap();
        assert_eq!(first.recv().unwrap().unwrap(), json!(1));
        assert_eq!(second.recv().unwrap().unwrap(), json!(2));
    }
    #[test]
    fn wakes_are_bounded_and_close_reload_timeout_release_their_reservations() {
        let mut broker = Broker::default();
        let mut calls = vec![];
        for _ in 0..4 {
            calls.push(waiting(&mut broker, 42));
        }
        assert!(broker.reserve(42, String::new(), None, json!({})).is_err());
        let (expired, _, ready) = calls.remove(0);
        broker.pending.remove(&expired);
        assert!(ready.recv().is_err());
        let (_, result, ready) = waiting(&mut broker, 42);
        broker.detach(42);
        assert!(result.recv().unwrap().unwrap_err().contains("detached"));
        assert!(ready.recv().is_err());
        let (_, result, ready) = waiting(&mut broker, 42);
        broker.disconnect();
        assert!(result.recv().unwrap().unwrap_err().contains("disconnected"));
        assert!(ready.recv().is_err());
        assert!(broker.pending.is_empty());
    }
    #[test]
    fn replies_require_target_attachment_and_are_single_use() {
        let mut broker = Broker::default();
        let (one, first) = reserve(&mut broker, 42, Some(7));
        let (two, second) = reserve(&mut broker, 42, Some(8));
        assert!(broker.reply(99, "attachment", one, json!(1), None).is_err());
        assert!(broker.reply(42, "old", one, json!(1), None).is_err());
        assert!(first.try_recv().is_err());
        broker.reply(42, "attachment", two, json!(2), None).unwrap();
        broker.reply(42, "attachment", one, json!(1), None).unwrap();
        assert_eq!(first.recv().unwrap().unwrap(), json!(1));
        assert_eq!(second.recv().unwrap().unwrap(), json!(2));
        assert!(broker
            .reply(42, "attachment", one, json!(99), None)
            .is_err());
    }
    #[test]
    fn detach_cancels_caller_and_target_without_touching_siblings() {
        let mut broker = Broker::default();
        let (one, target) = reserve(&mut broker, 42, Some(7));
        let (_, caller) = reserve(&mut broker, 8, Some(42));
        let (three, sibling) = reserve(&mut broker, 8, Some(9));
        broker.detach(42);
        assert!(target.recv().unwrap().unwrap_err().contains("detached"));
        assert!(caller.recv().unwrap().unwrap_err().contains("detached"));
        assert!(broker.reply(42, "attachment", one, json!(1), None).is_err());
        broker
            .reply(8, "attachment", three, json!(3), None)
            .unwrap();
        assert_eq!(sibling.recv().unwrap().unwrap(), json!(3));
    }
    #[test]
    fn concurrency_limits_and_failed_results_release_capacity() {
        let mut broker = Broker::default();
        let mut receivers = vec![];
        for target in 0..8 {
            for _ in 0..4 {
                receivers.push(reserve(&mut broker, target, None));
            }
        }
        assert!(broker.reserve(9, "a".into(), None, json!({})).is_err());
        let (id, receiver) = receivers.remove(0);
        broker
            .reply(0, "attachment", id, json!("wrong result"), None)
            .unwrap();
        assert!(receiver
            .recv()
            .unwrap()
            .unwrap_err()
            .starts_with("invalid_arguments"));
        assert!(broker.reserve(1, "a".into(), None, json!({})).is_err());
        assert!(broker.reserve(0, "a".into(), None, json!({})).is_ok());
    }
    #[test]
    fn reload_cancels_pending_requests_and_never_reuses_request_ids() {
        let mut broker = Broker::default();
        let (old, receiver) = reserve(&mut broker, 42, None);
        broker
            .providers
            .insert(42, ("attachment".into(), true, vec![]));
        broker.disconnect();
        assert!(receiver
            .recv()
            .unwrap()
            .unwrap_err()
            .contains("disconnected"));
        assert!(broker.providers.is_empty());
        let (new, receiver) = reserve(&mut broker, 42, None);
        assert_ne!(old, new);
        assert!(broker.reply(42, "attachment", old, json!(9), None).is_err());
        broker.reply(42, "attachment", new, json!(2), None).unwrap();
        assert_eq!(receiver.recv().unwrap().unwrap(), json!(2));
    }
    #[test]
    fn schemas_reject_unknown_missing_wrong_and_out_of_range_arguments() {
        let manifest = crate::plugins::manifest("terminal").unwrap();
        let state = &manifest["interactions"]["state"]["inputSchema"];
        for value in [
            json!({"lines":501}),
            json!({"lines":0}),
            json!({"lines":1.5}),
            json!({"lines":"10"}),
            json!({"unknown":true}),
        ] {
            assert!(validate(&value, state).is_err());
        }
        assert!(validate(&json!({}), state).is_ok());
        assert!(validate(&json!({"lines":500}), state).is_ok());
        let input = &manifest["interactions"]["actions"]["send-text"]["inputSchema"];
        assert!(validate(&json!({}), input).is_err());
        assert!(validate(&json!({"text":"日".repeat(3000)}), input).is_err());
        assert!(bounded(&json!("x".repeat(65_536))).is_err());
        let mut broker = Broker::default();
        let (id, receiver) = broker.reserve(1, "a".into(), None, json!({})).unwrap();
        broker
            .reply(1, "a", id, json!("x".repeat(65_536)), None)
            .unwrap();
        assert!(receiver.recv().unwrap().unwrap_err().contains("64 KiB"));
    }
    #[test]
    fn meeting_room_examples_and_results_match_declared_schemas() {
        let manifest = crate::plugins::manifest("meeting-room").unwrap();
        let interactions = &manifest["interactions"];
        let state = &interactions["state"];
        for example in state["examples"].as_array().unwrap() {
            validate(&example["args"], &state["inputSchema"]).unwrap();
        }
        assert!(validate(&json!({"limit":101}), &state["inputSchema"]).is_err());
        let message = |id: u64, tab: Value| json!({"id":id,"tabId":tab,"author":"Agent","text":"x".repeat(4096),"at":"2026-12-11T00:00:00Z"});
        let result = json!({
            "summary":"2 participant(s), 2 message(s)",
            "data":{
                "participants":[{"tabId":11,"name":"Claude"}],
                "messages":[message(1, Value::Null), message(2, json!(11))],
                "lastMessageId":2,"paused":false,"loading":false,"error":null
            },
            "observedAt":null,"stale":false
        });
        validate(&result, &state["outputSchema"]).unwrap();
        for (name, action) in interactions["actions"].as_object().unwrap() {
            for example in action["examples"].as_array().unwrap() {
                validate(&example["args"], &action["inputSchema"])
                    .unwrap_or_else(|e| panic!("{name}: {e}"));
                if !example["result"].is_null() {
                    validate(&example["result"], &action["outputSchema"])
                        .unwrap_or_else(|e| panic!("{name}: {e}"));
                }
            }
        }
        let post = &interactions["actions"]["post"]["inputSchema"];
        assert!(validate(&json!({"text":"x".repeat(4097)}), post).is_err());
        assert!(validate(&json!({"text":"Hi","fromTabId":0}), post).is_err());
        let skipped =
            json!({"id":1,"deliveredTo":[],"skipped":[{"tabId":4,"reason":"unavailable"}]});
        validate(&skipped, &interactions["actions"]["post"]["outputSchema"]).unwrap();
    }
}
