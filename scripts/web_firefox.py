"""Headless Firefox acceptance via geckodriver's local WebDriver endpoint."""
import json
import subprocess
import time
import urllib.request


def firefox(url, benchmark=False):
    address = "http://127.0.0.1:18444"
    driver = subprocess.Popen(["geckodriver", "--port", "18444", "--log", "fatal"],
                              stdout=subprocess.DEVNULL)
    session = ""

    def request(method, path, body=None):
        data = json.dumps(body).encode() if body is not None else None
        req = urllib.request.Request(address + session + path, data=data, method=method,
                                     headers={"Content-Type": "application/json"})
        with urllib.request.urlopen(req, timeout=40) as response:
            return json.load(response)["value"]

    def js(code):
        return request("POST", "/execute/sync", {"script": code, "args": []})

    try:
        for _ in range(100):
            if driver.poll() is not None:
                raise RuntimeError("Driver stopped")
            try:
                request("GET", "/status")
                break
            except OSError:
                time.sleep(.1)
        result = request("POST", "/session", {"capabilities": {"alwaysMatch": {
            "browserName": "firefox", "moz:firefoxOptions": {"args": ["-headless"]}}}})
        session = "/session/" + result["sessionId"]
        print("Firefox", result["capabilities"]["browserVersion"])
        for path, body in [("/url", {"url": url}), ("/refresh", {})]:
            start = time.monotonic()
            request("POST", path, body)
            for _ in range(150):
                if js("""if(!document.querySelector('.session-row.selected')) document.querySelector('.session-row .session-name')?.click();
                         return !!document.querySelector('.tab-terminal[aria-busy="false"] canvas')?.offsetWidth
                         && !location.hash && !document.querySelector('#web-status')"""):
                    break
                time.sleep(.1)
            else:
                raise AssertionError(js("return document.body.innerText.slice(0,400)"))
            print(path, "to canvas (ms)", round(1000*(time.monotonic()-start)))
            assert not js("return !!document.querySelector('.window-controls')")
        if benchmark:
            def key(letter):
                action = [{"type": kind, "value": letter} for kind in ("keyDown", "keyUp")]
                request("POST", "/actions", {"actions": [
                    {"type": "key", "id": "keyboard", "actions": action}]})
            measure(js, key)
    finally:
        if session:
            request("DELETE", "")
        driver.terminate()
        driver.wait(timeout=10)


def measure(js, key):
    import statistics
    js("""
      const field = document.querySelector('.terminal-echo-setting select');
      if(field?.value==='off'){
        field.value = 'adaptive';
        field.dispatchEvent(new Event('change', {bubbles:true}));
      }
    """)
    time.sleep(.25)
    js("document.querySelector('dialog[open] .primary')?.click()")
    time.sleep(.6)
    js("""
        const input = document.querySelector('[id^="tab-panel-"] textarea');
        input.focus();
        const canvas = input.closest('[id^="tab-panel-"]').querySelector('canvas');
        const proto = CanvasRenderingContext2D.prototype;
        const draw = proto.fillText;
        const pending = new Map();
        window.times = [];
        window.firstDraw = [];
        window.previews = [];
        const seen = new Set();
        window.starts = [];
        window.addEventListener('keydown', e => {
            if (e.target !== input || e.key.length !== 1) return;
            window.starts.push(performance.now());
            pending.set(e.key, performance.now());
            seen.delete(e.key);
        }, true);
        proto.fillText = function(text, ...args) {
            const result = draw.call(this, text, ...args);
            const preview = this.canvas.classList.contains('terminal-echo');
            if ((this.canvas === canvas || preview) && pending.has(text) && !seen.has(text)) {
                seen.add(text);
                const elapsed = performance.now() - pending.get(text);
                window.firstDraw.push(elapsed);
                if (preview) window.previews.push(elapsed);
            }
            if (this.canvas === canvas && pending.has(text)) {
                window.times.push(performance.now() - pending.get(text));
                pending.delete(text);
            }
            return result;
        };
    """)
    sample = "abcdefghijklmnopqrstuvwxyz0123"
    start = time.monotonic()
    for index, letter in enumerate(sample):
        time.sleep(max(0, start+index/30-time.monotonic()))
        key(letter)
    time.sleep(.7)
    starts, first, echoes, previews = js("return [starts,firstDraw,times,previews]")
    assert len(starts) == len(first) == len(echoes) == 30
    print("keys", len(starts), "rate", round(29_000/(starts[-1]-starts[0]), 1),
          "previews", len(previews))
    for label, values in [("first draw", first), ("confirmed", echoes)]:
        if values:
            print(label, len(values), "median", statistics.median(values),
                  "p95", statistics.quantiles(values,n=20,method="inclusive")[-1])
