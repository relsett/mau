"""The App Review video from the same run as the shots (scripts/readme-shots/run, SHOTS_VIDEO=1).

  python video.py capture <dir> <sync dir> <simulator udid>   until <dir>/stop exists
  python video.py make <dir> <sync dir> <out.mp4>

capture records the simulator's screen (simctl, the app only) and, beside it, the laptop's
screen as tmux text: the `term` session (the install line and the pairing QR) until the phone
has paired, then Herdr (`shots`). Never a picture of the Mac. make draws each laptop text once
with compose.py's terminal (headless Chrome), puts the phone's recording beside it with a
caption per step, in real time.
"""
import os
import re
import signal
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
W, H = 1920, 1080
# The phone: outer width, place; the screen inside it (compose.py's .phone: padding 2.8%).
PW, PX, PY = 424, 1420, 150
INSET = round(PW * 0.028)
SW = PW - 2 * INSET
SH = round(SW * 2868 / 1320)
SX, SY = PX + INSET, PY + INSET

# Caption per step, switched by the marks the UI test leaves in the sync dir.
CAPTIONS = [
    (None, "Install the Mau host with one command. It shows a QR code to pair the phone.",
     "In the simulator there is no camera, so the test hands the code to the app."),
    ("list", "Every agent running in Herdr on the computer shows up on the phone.", None),
    ("question", "An agent waits for approval on the computer. Answer it on the phone.", None),
    ("answered", "The agent goes on: the same session on both screens.", None),
    ("voice-start", "Dictate a reply. Speech is transcribed on the iPhone itself.",
     "In the simulator there is no microphone, so the test supplies the words."),
    ("voice", "The reply goes to the agent on the computer.", None),
    ("new-start", "Start a new agent in any Herdr workspace from the phone.", None),
    ("started", "Back at the computer, the new agent runs in Herdr.", None),
]


def now_ms():
    return int(time.time() * 1000)


def capture(d, sync, udid):
    os.makedirs(os.path.join(d, "laptop"), exist_ok=True)
    rec = subprocess.Popen(["xcrun", "simctl", "io", udid, "recordVideo", "--codec", "h264", "--force",
                            os.path.join(d, "phone.mp4")], stderr=subprocess.PIPE, text=True)
    # The recording's first frame: when simctl says so.
    for line in rec.stderr:
        if "Recording started" in line:
            break
    with open(os.path.join(d, "phone-t0"), "w") as f:
        f.write(str(now_ms()))
    last = None
    while not os.path.exists(os.path.join(d, "stop")):
        session = "shots" if os.path.exists(os.path.join(sync, "list")) else "term"
        r = subprocess.run(["tmux", "-L", "mau-shots", "capture-pane", "-e", "-p", "-t", session],
                           capture_output=True, text=True)
        if r.returncode == 0 and (session, r.stdout) != last:
            last = (session, r.stdout)
            with open(os.path.join(d, "laptop", "%d-%s.ansi" % (now_ms(), session)), "w") as f:
                f.write(r.stdout)
        time.sleep(0.25)
    rec.send_signal(signal.SIGINT)
    rec.wait(timeout=60)


def make(d, sync, out):
    d, sync = os.path.abspath(d), os.path.abspath(sync)
    sys.argv = [sys.argv[0], d, d, d]  # compose.py reads its dirs at import; none are written here
    sys.path.insert(0, HERE)
    import compose
    from PIL import Image, ImageDraw

    t0 = int(open(os.path.join(d, "phone-t0")).read())
    dur = float(subprocess.run(["ffprobe", "-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0",
                                os.path.join(d, "phone.mp4")], capture_output=True, text=True, check=True).stdout)
    # simctl says "Recording started" a few seconds before its first frame. The recording's last
    # change is the app leaving for the home screen right after the test's last mark ("done"):
    # that lines the two clocks up, and the video ends just before it.
    done = os.path.join(sync, "done")
    if os.path.exists(done):
        done = int(os.stat(done).st_mtime_ns // 1_000_000)
        scenes = subprocess.run(["ffmpeg", "-v", "info", "-i", os.path.join(d, "phone.mp4"), "-vf",
                                 "select='gt(scene,0.08)',showinfo", "-f", "null", "-"], capture_output=True, text=True).stderr
        last = [float(x) for x in re.findall(r"pts_time:([0-9.]+)", scenes)]
        if last and 0 <= done + 500 - int(max(last) * 1000) - t0 < 10_000:
            t0 = done + 500 - int(max(last) * 1000)
        end = min(t0 + int(dur * 1000), done + 300)
    else:
        end = t0 + int(dur * 1000)
    laptops = sorted(os.listdir(os.path.join(d, "laptop")), key=lambda n: int(n.split("-")[0]))
    marks = {}
    for name, *_ in CAPTIONS:
        p = os.path.join(sync, name or "")
        if name and os.path.exists(p):
            marks[name] = int(os.stat(p).st_mtime_ns // 1_000_000)
    caption_at = [(marks.get(n, t0) if n else t0, i) for i, (n, *_) in enumerate(CAPTIONS) if not n or n in marks]

    # The moments something changes, and what shows from each.
    times = sorted({max(t0, int(n.split("-")[0])) for n in laptops} | {max(t0, t) for t, _ in caption_at} | {t0})
    times = [t for t in times if t < end]
    segs = []
    for t in times:
        lap = max((n for n in laptops if int(n.split("-")[0]) <= t), key=lambda n: int(n.split("-")[0]), default=laptops[0])
        cap = max((c for c in caption_at if c[0] <= t), default=caption_at[0])[1]
        if segs and segs[-1][1] == (lap, cap):
            continue
        segs.append((t, (lap, cap)))

    work = os.path.join(d, "frames")
    os.makedirs(work, exist_ok=True)
    keys = sorted({k for _, k in segs})
    files = {}

    def body(lap, cap, top):
        title, note = CAPTIONS[cap][1], CAPTIONS[cap][2]
        term = lap.endswith("-term.ansi")
        cols, rows, fs = (120, 46, 13.0) if term else (112, 34, 15.6)
        y = 165 if term else 215
        b = compose.cap(title, 60, top + 46, 40, W - 120, align="center")
        if note:
            b += '<div class="note" style="left:60px;top:%dpx;width:%dpx;font-size:24px;text-align:center">%s</div>' % (top + 102, W - 120, note)
        b += ('<div style="position:absolute;left:0;top:%dpx;width:%dpx;height:%dpx;overflow:hidden">' % (top, W, H)
              + compose.laptop(os.path.join(d, "laptop", lap), 60, y, fs, cols=cols, rows=rows)
              + '<div class="phone" style="left:%dpx;top:%dpx;--pw:%dpx;height:%dpx"></div></div>' % (PX, PY, PW, SH + 2 * INSET))
        return b

    # Several frames to a page, one under another: one Chrome for each batch.
    batch = 10
    for i in range(0, len(keys), batch):
        part = keys[i:i + batch]
        html = "".join(body(lap, cap, j * H) for j, (lap, cap) in enumerate(part))
        page = compose.render("batch%04d" % i, W, H * len(part), html, work)
        im = Image.open(page)
        for j, k in enumerate(part):
            f = os.path.join(work, "f%05d.png" % (i + j))
            im.crop((0, j * H, W, (j + 1) * H)).save(f)
            files[k] = f
        os.remove(page)

    with open(os.path.join(work, "list.txt"), "w") as f:
        for n, (t, k) in enumerate(segs):
            nxt = segs[n + 1][0] if n + 1 < len(segs) else end
            f.write("file '%s'\nduration %.3f\n" % (files[k], (nxt - t) / 1000))
        f.write("file '%s'\n" % files[segs[-1][1]])

    # The screen's rounded corners, and the Dynamic Island over the recording.
    mask = Image.new("L", (SW, SH), 0)
    ImageDraw.Draw(mask).rounded_rectangle((0, 0, SW - 1, SH - 1), radius=round(PW * 0.12), fill=255)
    mask.save(os.path.join(work, "mask.png"))
    iw, ih = round(PW * 0.27), round(PW * 0.078)
    island = Image.new("RGBA", (iw, ih), (0, 0, 0, 0))
    ImageDraw.Draw(island).rounded_rectangle((0, 0, iw - 1, ih - 1), radius=ih // 2, fill=(0, 0, 0, 255))
    island.save(os.path.join(work, "island.png"))

    os.makedirs(os.path.dirname(os.path.abspath(out)), exist_ok=True)
    flt = (f"[1:v]fps=30,scale={SW}:{SH},format=rgba[p];[2:v]format=gray,scale={SW}:{SH}[m];[p][m]alphamerge[pm];"
           f"[0:v]fps=30,format=rgba[bg];[bg][pm]overlay={SX}:{SY}:shortest=1[a];"
           f"[a][3:v]overlay={PX + (PW - iw) // 2}:{PY + round(PW * 0.052)}:shortest=1[b];"
           "[b]format=yuv420p[v]")
    subprocess.run(["ffmpeg", "-v", "error", "-y", "-f", "concat", "-safe", "0", "-i", os.path.join(work, "list.txt"),
                    "-i", os.path.join(d, "phone.mp4"), "-loop", "1", "-t", "%.3f" % dur, "-i", os.path.join(work, "mask.png"),
                    "-loop", "1", "-t", "%.3f" % dur, "-i", os.path.join(work, "island.png"),
                    "-filter_complex", flt, "-map", "[v]", "-t", "%.3f" % ((end - t0) / 1000), "-r", "30", "-c:v", "libx264", "-preset", "slow", "-crf", "20",
                    "-movflags", "+faststart", out], check=True)
    print(out)


if __name__ == "__main__":
    {"capture": capture, "make": make}[sys.argv[1]](*sys.argv[2:])
