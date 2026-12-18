"""Headless Firefox acceptance via geckodriver's local WebDriver endpoint."""
import json
import subprocess
import time
import urllib.request


def firefox(url):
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
                if js("""return !!document.querySelector('.tab-terminal[aria-busy="false"] canvas')
                         && !location.hash && !document.querySelector('#web-status')"""):
                    break
                time.sleep(.1)
            else:
                raise AssertionError(js("return document.body.innerText.slice(0,400)"))
            print(path, "to canvas (ms)", round(1000*(time.monotonic()-start)))
            assert not js("return !!document.querySelector('.window-controls')")
    finally:
        if session:
            request("DELETE", "")
        driver.terminate()
        driver.wait(timeout=10)
