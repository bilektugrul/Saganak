"""Screenshots of the popup in headless Firefox: popshot.py <page url> <out.png> [width] [dark]."""
import base64, os, subprocess, sys, time
sys.path.insert(0, os.path.dirname(__file__))
from mn import Marionette

BROWSER = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
subprocess.run(["node", os.path.join(BROWSER, "build.mjs"), "firefox"], check=True)
EXT = os.path.join(BROWSER, "dist", "firefox")
url, out = sys.argv[1], sys.argv[2]
width = int(sys.argv[3]) if len(sys.argv) > 3 else 460
dark = len(sys.argv) > 4 and sys.argv[4] == "dark"

m = Marionette(EXT)
try:
    if dark:
        m.js("Services.prefs.setIntPref('layout.css.prefers-color-scheme.content-override', 0)", ctx="chrome")
    m.go(url)
    time.sleep(8)
    host = m.js("return WebExtensionPolicy.getByID(arguments[0]).mozExtensionHostname", [m.addon], ctx="chrome")
    m.context("content")
    h = m.cmd("WebDriver:NewWindow", {"type": "tab"})["handle"]
    m.cmd("WebDriver:SwitchToWindow", {"handle": h})
    m.cmd("WebDriver:Navigate", {"url": f"moz-extension://{host}/options.html"})
    tab = m.cmd("WebDriver:ExecuteAsyncScript", {"script": "const d=arguments[arguments.length-1]; browser.tabs.query({}).then(a=>d(a.find(t=>!t.url.startsWith('moz-extension:')).id))", "sandbox": None})["value"]
    m.cmd("WebDriver:Navigate", {"url": f"moz-extension://{host}/popup.html?tab={tab}"})
    m.cmd("WebDriver:SetWindowRect", {"width": width + 60, "height": 760})
    time.sleep(3)
    m.js(f"document.body.classList.remove('full'); document.body.style.width='{width}px'; document.body.style.margin='0'")
    if os.environ.get("POPSHOT_JS"):
        m.js(os.environ["POPSHOT_JS"])
        time.sleep(1)
    png = m.cmd("WebDriver:TakeScreenshot", {"full": False})["value"]
    open(out, "wb").write(base64.b64decode(png))
finally:
    m.quit()
