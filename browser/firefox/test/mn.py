"""Headless Firefox driven over Marionette, with the extension installed temporarily."""
import json, os, socket, subprocess, sys, tempfile, time

FIREFOX = r"C:\Program Files\Mozilla Firefox\firefox.exe"

class Marionette:
    def __init__(self, ext_dir, headless=True):
        self.profile = tempfile.mkdtemp(prefix="saganak-ff-", dir=r"C:\jtmp")
        with open(os.path.join(self.profile, "user.js"), "w") as f:
            f.write('user_pref("marionette.port", 0);\nuser_pref("browser.shell.checkDefaultBrowser", false);\n'
                    'user_pref("media.autoplay.default", 0);\nuser_pref("browser.aboutwelcome.enabled", false);\n'
                    'user_pref("datareporting.policy.dataSubmissionEnabled", false);\n')
        args = [FIREFOX, "-marionette", "-no-remote", "-profile", self.profile]
        if headless: args.append("-headless")
        self.proc = subprocess.Popen(args, env=dict(os.environ, MOZ_REMOTE_ALLOW_SYSTEM_ACCESS="1"), stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        port_file = os.path.join(self.profile, "MarionetteActivePort")
        for _ in range(200):
            if os.path.exists(port_file) and open(port_file).read().strip(): break
            time.sleep(0.1)
        port = int(open(port_file).read().strip())
        self.sock = socket.create_connection(("127.0.0.1", port))
        self.buf = b""
        self._read()
        self.mid = 0
        self.cmd("WebDriver:NewSession", {"capabilities": {}})
        self.addon = self.cmd("Addon:Install", {"path": ext_dir, "temporary": True})["value"]

    def _read(self):
        while b":" not in self.buf: self.buf += self.sock.recv(65536)
        n, rest = self.buf.split(b":", 1)
        n = int(n)
        while len(rest) < n: rest += self.sock.recv(65536)
        self.buf = rest[n:]
        return json.loads(rest[:n])

    def cmd(self, name, params=None):
        self.mid += 1
        data = json.dumps([0, self.mid, name, params or {}]).encode()
        self.sock.sendall(str(len(data)).encode() + b":" + data)
        while True:
            msg = self._read()
            if msg[1] == self.mid:
                if msg[2]: raise RuntimeError(json.dumps(msg[2])[:600])
                return msg[3]

    def context(self, ctx): self.cmd("Marionette:SetContext", {"value": ctx})
    def go(self, url): self.context("content"); self.cmd("WebDriver:Navigate", {"url": url})
    def js(self, script, args=None, ctx="content"):
        self.context(ctx)
        return self.cmd("WebDriver:ExecuteScript", {"script": script, "args": args or [], "sandbox": None})["value"]

    def listed(self):
        """What the extension lists for each tab, as JSON text."""
        host = self.js("return WebExtensionPolicy.getByID(arguments[0]).mozExtensionHostname", [self.addon], ctx="chrome")
        self.context("content")
        main = self.cmd("WebDriver:GetWindowHandle")["value"]
        if not getattr(self, "ext_tab", None):
            self.ext_tab = self.cmd("WebDriver:NewWindow", {"type": "tab"})["handle"]
            self.cmd("WebDriver:SwitchToWindow", {"handle": self.ext_tab})
            self.cmd("WebDriver:Navigate", {"url": f"moz-extension://{host}/options.html"})
        else:
            self.cmd("WebDriver:SwitchToWindow", {"handle": self.ext_tab})
        try:
            return self.cmd("WebDriver:ExecuteAsyncScript", {"script": """
const done = arguments[arguments.length - 1];
browser.tabs.query({}).then(async (all) => {
  const out = [];
  for (const tab of all) if (!tab.url.startsWith("moz-extension:")) out.push(Object.assign({ tab: tab.url }, await browser.runtime.sendMessage({ type: "list", tabId: tab.id })));
  done(JSON.stringify(out));
}).catch(e => done("ERR " + e));""", "sandbox": None})["value"]
        finally:
            self.cmd("WebDriver:SwitchToWindow", {"handle": main})

    def quit(self):
        try: self.cmd("Marionette:Quit")
        except Exception: pass
        try: self.proc.wait(10)
        except Exception: self.proc.kill()
