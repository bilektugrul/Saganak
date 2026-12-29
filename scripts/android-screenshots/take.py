"""Downloads sample files in the app on an emulator and takes the README's Android screenshots."""

import subprocess
import sys
import time
from pathlib import Path

import uiautomator2

APP = "dev.saganak"
SITE = "http://files.example.com/"
OUT = Path(sys.argv[2])


def adb(*args):
    return subprocess.run(["adb", *args], check=True, capture_output=True, text=True).stdout


def shell(command):
    return adb("shell", command)


def prepare(apk):
    adb("root")
    adb("wait-for-device")
    Path("hosts").write_text("127.0.0.1 localhost\n10.0.2.2 files.example.com\n")
    adb("push", "hosts", "/data/local/tmp/hosts")
    shell("chcon u:object_r:system_file:s0 /data/local/tmp/hosts")
    shell("chmod 644 /data/local/tmp/hosts")
    shell("mount -o bind /data/local/tmp/hosts /system/etc/hosts")
    adb("install", apk)
    shell(f"pm grant {APP} android.permission.POST_NOTIFICATIONS")
    shell(f"appops set {APP} MANAGE_EXTERNAL_STORAGE allow")
    shell(f"appops set {APP} SCHEDULE_EXACT_ALARM allow")
    shell(f"dumpsys deviceidle whitelist +{APP}")
    shell("cmd uimode night no")
    shell("settings put global hide_error_dialogs 1")
    shell("settings put global sysui_demo_allowed 1")
    demo = "am broadcast -a com.android.systemui.demo -e command"
    shell(f"{demo} enter")
    shell(f"{demo} clock -e hhmm 0941")
    shell(f"{demo} battery -e level 100 -e plugged false")
    shell(f"{demo} network -e wifi show -e level 4 -e fully true")
    shell(f"{demo} notifications -e visible false")


def save(name):
    time.sleep(2)
    with open(OUT / f"{name}.png", "wb") as file:
        subprocess.run(["adb", "exec-out", "screencap", "-p"], check=True, stdout=file)
    print("saved", name, flush=True)


def tap(d, **what):
    item = d(**what)
    if not item.wait(timeout=30):
        raise RuntimeError(f"{what} isn't on the screen")
    item.click()
    time.sleep(1)


def open_form(d, name):
    shell(f"am start -n {APP}/.MainActivity -a android.intent.action.VIEW -d {SITE}{name}")
    if not d(text="Resuming is supported").wait(timeout=60):
        raise RuntimeError(f"no form for {name}")
    time.sleep(1)


def add(d, name):
    open_form(d, name)
    for _ in range(4):
        if d(text="Download").exists:
            break
        d.swipe(540, 1900, 540, 700, 0.2)
        time.sleep(1)
    tap(d, text="Download")
    if not d(textContains=name).wait(timeout=30):
        raise RuntimeError(f"{name} isn't in the list")


def take(d):
    add(d, "lecture-notes-2026.pdf")
    add(d, "city-plan.dwg")
    add(d, "mountain-hike-4k.mp4")
    time.sleep(20)
    tap(d, textContains="mountain-hike-4k.mp4")
    tap(d, text="Pause")
    d.press("back")
    add(d, "map-data-europe.zip")
    add(d, "linux-26.10-desktop-amd64.iso")
    add(d, "sky-documentary-episode-1.mp4")
    time.sleep(35)
    save("list")
    tap(d, textContains="linux-26.10-desktop-amd64.iso")
    save("details")
    d.press("back")
    shell("cmd uimode night yes")
    time.sleep(3)
    save("list-dark")
    shell("cmd uimode night no")
    time.sleep(3)
    tap(d, description="More")
    tap(d, text="Settings")
    save("settings")
    d.press("back")
    tap(d, description="More")
    tap(d, text="Statistics")
    save("statistics")
    d.press("back")
    open_form(d, "conference-opening-session.mkv")
    save("add")


OUT.mkdir(parents=True, exist_ok=True)
prepare(sys.argv[1])
device = uiautomator2.connect()
try:
    take(device)
except Exception:
    save("failed")
    (OUT / "failed.xml").write_text(device.dump_hierarchy(), encoding="utf-8")
    raise
