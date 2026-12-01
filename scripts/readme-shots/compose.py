"""Renders the README frames and the App Store set from the captures of scripts/readme-shots/run.

  python compose.py <raw dir> <readme out dir> <appstore out dir>

<raw dir> holds en/ and ru/ (each: *.ansi laptop captures, phone/*.png). The laptop screen is
Herdr's text and colors from tmux, drawn here in a terminal font; device frames are plain
CSS. Pages are rendered with headless Chrome (a throwaway profile) and saved as PNG without
alpha; README frames also at 1000 px wide as JPEG.
"""
import html
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unicodedata

from PIL import Image

CHROME = os.environ.get("CHROME", "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome")
RAW, README, STORE = (os.path.abspath(a) for a in sys.argv[1:4])
WORK = tempfile.mkdtemp(prefix="mau-compose-")

TERM_BG, TERM_FG = "1e1e2e", "cdd6f4"
PALETTE = ["45475a", "f38ba8", "a6e3a1", "f9e2af", "89b4fa", "f5c2e7", "94e2d5", "bac2de",
           "585b70", "f38ba8", "a6e3a1", "f9e2af", "89b4fa", "f5c2e7", "94e2d5", "a6adc8"]


def xterm256(n):
    if n < 16:
        return PALETTE[n]
    if n < 232:
        n -= 16
        steps = [0, 95, 135, 175, 215, 255]
        return "%02x%02x%02x" % (steps[n // 36], steps[(n // 6) % 6], steps[n % 6])
    v = 8 + (n - 232) * 10
    return "%02x%02x%02x" % (v, v, v)


def cell_width(ch):
    return 2 if unicodedata.east_asian_width(ch) in ("W", "F") else 1


def ansi_to_rows(text):
    """[(char, fg, bg, bold, dim)] per row."""
    rows = []
    for line in text.split("\n"):
        st = {"fg": None, "bg": None, "b": False, "d": False, "rev": False}
        cells = []
        i = 0
        while i < len(line):
            m = re.match(r"\x1b\[([0-9;]*)m", line[i:])
            if m:
                ps = [int(x) if x else 0 for x in m.group(1).split(";")] if m.group(1) else [0]
                k = 0
                while k < len(ps):
                    p = ps[k]
                    if p == 0:
                        st = {"fg": None, "bg": None, "b": False, "d": False, "rev": False}
                    elif p == 1:
                        st["b"] = True
                    elif p == 2:
                        st["d"] = True
                    elif p == 22:
                        st["b"] = st["d"] = False
                    elif p == 7:
                        st["rev"] = True
                    elif p == 27:
                        st["rev"] = False
                    elif 30 <= p <= 37:
                        st["fg"] = PALETTE[p - 30]
                    elif 90 <= p <= 97:
                        st["fg"] = PALETTE[p - 90 + 8]
                    elif 40 <= p <= 47:
                        st["bg"] = PALETTE[p - 40]
                    elif 100 <= p <= 107:
                        st["bg"] = PALETTE[p - 100 + 8]
                    elif p == 39:
                        st["fg"] = None
                    elif p == 49:
                        st["bg"] = None
                    elif p in (38, 48) and k + 1 < len(ps):
                        key = "fg" if p == 38 else "bg"
                        if ps[k + 1] == 5 and k + 2 < len(ps):
                            st[key] = xterm256(ps[k + 2]); k += 2
                        elif ps[k + 1] == 2 and k + 4 < len(ps):
                            st[key] = "%02x%02x%02x" % tuple(ps[k + 2:k + 5]); k += 4
                    k += 1
                i += m.end()
                continue
            m = re.match(r"\x1b\[[0-9;?]*[A-Za-z]|\x1b\][^\x07]*\x07", line[i:])
            if m:
                i += m.end()
                continue
            ch = line[i]
            fg, bgc = st["fg"], st["bg"]
            if st["rev"]:
                fg, bgc = bgc or TERM_BG, fg or TERM_FG
            cells.append((ch, fg, bgc, st["b"], st["d"]))
            i += 1
        rows.append(cells)
    while rows and not rows[-1]:
        rows.pop()
    return rows


def terminal_html(path, cols, rows_n, crop=None):
    """The screen as a grid of fixed cells. crop=(col0, row0, col1, row1)."""
    with open(path, encoding="utf-8", errors="replace") as f:
        rows = ansi_to_rows(f.read())
    rows = (rows + [[]] * rows_n)[:rows_n]
    c0, r0, c1, r1 = crop or (0, 0, cols, rows_n)
    out = []
    for r in rows[r0:r1]:
        col = 0
        spans = []
        for ch, fg, bgc, b, d in r:
            w = cell_width(ch)
            if col >= c0 and col + w <= c1 and ch == "\u2580":
                # The host's QR: upper and lower half blocks, drawn as two square halves in pure
                # black and white so the code stays readable.
                pure = lambda c, d: {PALETTE[0]: "000000", PALETTE[15]: "ffffff"}.get(c or d, c or d)
                top, bottom = pure(fg, TERM_FG), pure(bgc, TERM_BG)
                spans.append('<span class="c" style="background:linear-gradient(#%s 50%%, #%s 50%%)">&nbsp;</span>' % (top, bottom))
            elif col >= c0 and col + w <= c1:
                style = []
                if fg:
                    style.append("color:#" + fg)
                if bgc:
                    style.append("background:#" + bgc)
                if b:
                    style.append("font-weight:700")
                if d:
                    style.append("opacity:.6")
                cls = "c" if w == 1 else "c w"
                if ch in "│┃":
                    cls += " v"
                spans.append('<span class="%s" style="%s">%s</span>' % (cls, ";".join(style), html.escape(ch) if ch != " " else "&nbsp;"))
            col += w
        while col < c1:
            spans.append('<span class="c">&nbsp;</span>')
            col += 1
        out.append('<div class="r">%s</div>' % "".join(spans))
    return '<div class="term" style="--cols:%d;--rows:%d">%s</div>' % (c1 - c0, r1 - r0, "".join(out))


BASE_CSS = """
* { box-sizing: border-box; margin: 0; padding: 0; }
html, body { background: var(--page); }
body { font-family: -apple-system, "SF Pro Display", "Helvetica Neue", system-ui, sans-serif; color: #1d1d1f;
       -webkit-font-smoothing: antialiased; position: relative; overflow: hidden; }
:root { --page: #f4f5f7; --accent: #1F57E8; }
.term { background: #%(bg)s; color: #%(fg)s; font-family: Menlo, monospace; font-size: var(--fs);
        line-height: 1.22; width: calc(var(--cols) * 1ch + 2.4ch); padding: .9ch 1.2ch; white-space: pre; }
.term .r { height: 1.22em; display: flex; }
.term .c { display: inline-block; width: 1ch; text-align: center; overflow: visible; }
.term .w { width: 2ch; }
.term .v { transform: scaleY(1.25); }
.laptop { position: absolute; }
.laptop .lid { background: #232427; border-radius: calc(var(--fs) * 1.6); padding: calc(var(--fs) * 1.7) calc(var(--fs) * 1.4) calc(var(--fs) * 2.2);
               box-shadow: 0 30px 80px rgba(20, 24, 40, .22), inset 0 0 0 2px #3a3b40; }
.laptop .screen { border-radius: calc(var(--fs) * .35); overflow: hidden; }
.laptop .base { height: calc(var(--fs) * 1.5); margin: 0 -6%%; background: linear-gradient(#d9dadf, #b9bbc2);
                border-radius: 0 0 calc(var(--fs) * 2.4) calc(var(--fs) * 2.4); position: relative;
                box-shadow: 0 24px 40px rgba(20, 24, 40, .18); }
.laptop .base::before { content: ""; position: absolute; left: 50%%; top: 0; width: 16%%; height: 42%%; transform: translateX(-50%%);
                        background: #a9abb3; border-radius: 0 0 calc(var(--fs)) calc(var(--fs)); }
.phone { position: absolute; background: #1c1c1e; border-radius: calc(var(--pw) * .145); padding: calc(var(--pw) * .028);
         width: var(--pw); box-shadow: 0 40px 90px rgba(20, 24, 40, .28), inset 0 0 0 3px #3a3a3e; }
.phone img { display: block; width: 100%%; border-radius: calc(var(--pw) * .12); }
.phone .island { position: absolute; left: 50%%; transform: translateX(-50%%); top: calc(var(--pw) * .052);
                 width: calc(var(--pw) * .27); height: calc(var(--pw) * .078); background: #000; border-radius: 999px; }
.caption { position: absolute; font-weight: 700; letter-spacing: -0.02em; line-height: 1.1; white-space: nowrap; }
.step { color: var(--accent); font-weight: 700; letter-spacing: .02em; }
.note { position: absolute; font-weight: 600; color: #4a4d57; }
.inset { position: absolute; border-radius: 18px; overflow: hidden; box-shadow: 0 30px 70px rgba(20, 24, 40, .3); }\n.pill { position: absolute; z-index: 4; font-weight: 700; color: #1d1d1f; display: flex; align-items: center; gap: .45em; }
.pill .n { display: inline-flex; align-items: center; justify-content: center; width: 1.6em; height: 1.6em; border-radius: 50%%;
           background: var(--accent); color: #fff; font-size: .8em; }
.inset-head { background: #2b2d3a; color: #cdd6f4; font: 600 22px -apple-system, system-ui, sans-serif; padding: 14px 22px; }
""" % {"bg": TERM_BG, "fg": TERM_FG}


FIT = """<script>
for (const c of document.querySelectorAll('.caption')) {
  let size = parseFloat(getComputedStyle(c).fontSize);
  while (c.scrollWidth > c.clientWidth + 1 && size > 20) { size -= 1; c.style.fontSize = size + 'px'; }
}
</script>"""


def laptop(ansi, x, y, fs, crop=None, cols=112, rows=34, z=1):
    """x=None: centered."""
    where = "left:50%;transform:translateX(-50%)" if x is None else "left:%dpx" % x
    return ('<div class="laptop" style="%s;top:%dpx;--fs:%.2fpx;font-size:%.2fpx;z-index:%d"><div class="lid"><div class="screen">%s</div></div>'
            '<div class="base"></div></div>') % (where, y, fs, fs, z, terminal_html(ansi, cols, rows, crop))


def phone(img, x, y, w, z=2, cover=None):
    """cover=(y0, y1, color): rows of the screenshot (its pixels) painted over in its own color."""
    extra = ""
    if cover:
        y0, y1, color = cover
        pad = w * 0.028
        scale = (w - 2 * pad) / Image.open(img).width
        extra = ('<div style="position:absolute;left:%.1fpx;width:%.1fpx;top:%.1fpx;height:%.1fpx;background:rgb%s"></div>'
                 % (pad, w - 2 * pad, pad + y0 * scale, (y1 - y0) * scale, str(color)))
    return '<div class="phone" style="left:%dpx;top:%dpx;--pw:%dpx;z-index:%d"><img src="file://%s">%s<div class="island"></div></div>' % (x, y, w, z, img, extra)


def fine_print(img):
    """The pairing screen's small print under "Try the demo": it names the relay's price, and
    the store's screenshots carry no prices (App Review 2.3.7). Its rows and the color around it."""
    im = Image.open(img).convert("RGB")
    W, H = im.size
    bg = im.getpixel((20, int(H * 0.87)))
    bands, band = [], None
    for y in range(int(H * 0.6), int(H * 0.97)):
        ink = any(sum(abs(a - b) for a, b in zip(im.getpixel((x, y)), bg)) > 60 for x in range(0, W, 4))
        if ink and band is None:
            band = [y, y]
        elif ink:
            band[1] = y
        elif band and y - band[1] > 25:
            bands.append(band)
            band = None
    if band:
        bands.append(band)
    # Scan QR code, Try the demo, the small print: the last one, a little wider.
    if len(bands) < 3:
        return None
    y0, y1 = bands[-1]
    return (y0 - 16, y1 + 16, bg)


def render(name, width, height, body, out_dir):
    page = os.path.join(WORK, name + ".html")
    with open(page, "w") as f:
        f.write('<!doctype html><html><head><meta charset="utf-8"><style>%s body{width:%dpx;height:%dpx}</style></head><body>%s%s</body></html>'
                % (BASE_CSS, width, height, body, FIT))
    shot = os.path.join(WORK, name + ".png")
    profile = os.path.join(WORK, "chrome-profile")
    subprocess.run([CHROME, "--headless=new", "--disable-gpu", "--hide-scrollbars", "--no-first-run", "--no-default-browser-check",
                    "--user-data-dir=" + profile, "--allow-file-access-from-files", "--force-device-scale-factor=1",
                    "--window-size=%d,%d" % (width, height), "--screenshot=" + shot, "file://" + page],
                   check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    im = Image.open(shot).convert("RGB")
    assert im.size == (width, height), (name, im.size)
    os.makedirs(out_dir, exist_ok=True)
    out = os.path.join(out_dir, name + ".png")
    im.save(out, optimize=True)
    return out


def small(png, out_dir):
    """1000 px wide for the README, under 300 KB."""
    im = Image.open(png).convert("RGB")
    im = im.resize((1000, round(im.height * 1000 / im.width)), Image.LANCZOS)
    name = os.path.splitext(os.path.basename(png))[0]
    out = os.path.join(out_dir, name + "-1000.jpg")
    for q in (90, 86, 82, 78, 72):
        im.save(out, quality=q, optimize=True, progressive=True)
        if os.path.getsize(out) < 300_000:
            break
    return out


def cap(text, x, y, size, width, color="#1d1d1f", align="left"):
    return '<div class="caption" style="left:%dpx;top:%dpx;font-size:%dpx;width:%dpx;color:%s;text-align:%s">%s</div>' % (
        x, y, size, width, color, align, text)


# ------------------------------------------------------------------ README
def pill(text, x, y, size=26):
    """A step's number and name above its screen."""
    n, _, name = text.partition(" ")
    return ('<div class="pill" style="left:%dpx;top:%dpx;font-size:%dpx"><span class="n">%s</span>%s</div>'
            % (x, y, size, html.escape(n), html.escape(name)))


def last_rows_from(path, needle, fallback):
    with open(path, encoding="utf-8", errors="replace") as f:
        plain = [re.sub(r"\x1b\[[0-9;]*m", "", l) for l in f.read().split("\n")]
    return next((i for i, l in enumerate(plain) if needle in l), fallback)


def readme(lang="en"):
    r = os.path.join(RAW, lang)
    L = lambda n: os.path.join(r, n + ".ansi")
    P = lambda n: os.path.join(r, "phone", n + ".png")
    out = []
    W = 2000

    def story(n, title, sub):
        return ('<div class="caption" style="left:120px;top:84px;font-size:30px"><span class="step">%d</span></div>' % n
                + cap(html.escape(title), 120, 130, 62, 1760)
                + '<div class="note" style="left:122px;top:220px;font-size:30px;width:1760px;font-weight:500">%s</div>' % html.escape(sub))

    # Hero
    body = cap("Answer your coding agents from your phone", 140, 96, 72, 2120)
    body += '<div class="note" style="left:144px;top:196px;font-size:32px;font-weight:500">The same Herdr sessions on your computer and your phone, live.</div>'
    body += laptop(L("l1-start"), 170, 320, 17.0)
    body += phone(P("01-list"), 1800, 262, 410)
    out.append(render("00-hero", 2400, 1200, body, README))

    # 1. Setup: one line on the Mac, one scan on the phone
    body = story(1, "One QR code is all the setup it takes", "Run one command on your computer and scan the code with your phone. There is nothing else to set up.")
    body += pill("1 Install", 120, 330) + laptop(L("l0-install"), 120, 390, 10.4, cols=120, rows=46)
    body += pill("2 Scan", 1060, 330) + phone(P("00-pair"), 1060, 390, 380)
    body += pill("3 Done", 1500, 330) + phone(P("01-list"), 1500, 390, 380)
    out.append(render("01-zero-setup", W, 1330, body, README))

    # 2. Herdr on the laptop
    body = story(2, "Run your agents in Herdr, as you always do", "Claude Code, Codex and Oh My Pi side by side, each in its own pane.")
    body += laptop(L("l1-start"), None, 330, 18.0)
    out.append(render("02-vibe-code-in-herdr", W, 1300, body, README))

    # 3. The phone: the same workspaces and agents; the question answered
    body = story(3, "Approve edits and answer questions with a tap", "Away from your desk, the agent's questions come to you as cards.")
    body += phone(P("01-list"), 520, 320, 420) + phone(P("02-question"), 1060, 320, 420)
    out.append(render("03-keep-going-on-your-phone", W, 1330, body, README))

    # 4. By voice
    body = story(4, "Dictate replies, transcribed on your iPhone", "Whisper large-v3 turbo runs on the iPhone's Neural Engine. Your voice never leaves the device.")
    body += phone(P("04-voice-recording"), 520, 320, 420) + phone(P("07-voice-sent"), 1060, 320, 420)
    out.append(render("04-reply-by-voice", W, 1330, body, README))

    # 5. A new agent from the phone, in a Herdr workspace
    body = story(5, "Start a new agent in any Herdr workspace", "Pick a folder and a workspace, give it its first task, and it starts on your computer.")
    body += phone(P("08-new-sheet"), 520, 320, 420) + phone(P("09-new-chat"), 1060, 320, 420)
    out.append(render("05-start-from-the-phone", W, 1330, body, README))

    # 6. Back at the laptop
    body = story(6, "Every session resumes on your computer", "Everything you did on the phone is already there, in the same pane.")
    body += laptop(L("l4-new"), 110, 330, 16.0)
    r0 = last_rows_from(L("l5-website"), "Bash(npm test", 22)
    body += ('<div class="inset" style="left:1120px;top:760px;z-index:3;--fs:14.5px"><div class="inset-head">website · Pricing page redesign</div>%s</div>'
             % terminal_html(L("l5-website"), 112, 34, (26, r0, 112, 34)))
    out.append(render("06-back-at-the-laptop", W, 1300, body, README))
    for o in out:
        small(o, README)


# ------------------------------------------------------------------ App Store
CAPTIONS = {
    "en": ["Answer your coding agents\nfrom your phone",
           "One QR code is all\nthe setup it takes",
           "Approve edits and answer\nquestions with a tap",
           "Dictate replies, transcribed\non your iPhone",
           "Start a new agent\nin any Herdr workspace",
           "Every session resumes\non your computer",
           "All your agents at a glance,\nby workspace"],
    "ru": ["Отвечайте своим агентам\nс телефона",
           "Вся настройка —\nодин QR-код",
           "Одобряйте правки и отвечайте\nодним касанием",
           "Диктуйте ответы — речь\nраспознаётся на iPhone",
           "Запускайте агентов\nв любом пространстве Herdr",
           "Любая сессия продолжается\nна компьютере с того же места",
           "Все агенты на одном экране,\nпо пространствам"],
}
# Slide 7: the lock screen with a notification and the Live Activity (the run's 11-lock, or a
# ready screenshot in SHOTS_SLIDE7, "{lang}" in it for each language).
NOTIFY = {"en": "Know when an agent\nneeds you", "ru": "Узнайте, когда агент\nвас ждёт"}
STEPS = {"en": ["1 Install", "2 Scan"], "ru": ["1 Установите", "2 Отсканируйте"]}


def inset(ansi, x, y, fs, crop, head, cols=112, rows=34, z=3):
    """A piece of the laptop's screen, big enough to read, as a window with a title."""
    where = "left:50%;transform:translateX(-50%)" if x is None else "left:%dpx" % x
    return ('<div class="inset" style="%s;top:%dpx;z-index:%d;--fs:%.1fpx"><div class="inset-head" style="font-size:%dpx">%s</div>%s</div>'
            % (where, y, z, fs, round(fs * 1.2), html.escape(head), terminal_html(ansi, cols, rows, crop)))


def slide7(lang):
    """The lock screen for slide 7: SHOTS_SLIDE7 when it is there for `lang`, else the run's."""
    for path in (os.environ.get("SHOTS_SLIDE7", "").replace("{lang}", lang), os.path.join(RAW, lang, "phone", "11-lock.png")):
        if path and os.path.exists(path):
            return path
    return None


def appstore(lang, lock=True):
    """lock: slide 7 is the lock screen (every language has one), else the list by workspace."""
    r = os.path.join(RAW, lang)
    L = lambda n: os.path.join(r, n + ".ansi")
    P = lambda n: os.path.join(r, "phone", n + ".png")
    c = CAPTIONS[lang]
    out_dir = os.path.join(STORE, lang)
    # Nothing left from a run before (a slide 7 of the other kind).
    shutil.rmtree(out_dir, ignore_errors=True)
    W, H = 1320, 2868
    outs = []

    size = {"en": 84, "ru": 72}[lang]

    def top(text):
        return cap(html.escape(text).replace("\n", "<br>"), 50, 150, size, 1220, align="center")

    # 01 hero: Herdr on the laptop, the phone big over its corner
    body = top(c[0]) + laptop(L("l1-start"), 40, 410, 11.6) + phone(P("01-list"), 400, 800, 880)
    outs.append(render("01-hero", W, H, body, out_dir))
    # 02 setup: the install line and its code, then the phone that scans it
    s = STEPS[lang]
    body = top(c[1]) + pill(s[0], 300, 400, 34) + laptop(L("l0-install"), None, 460, 9.6, crop=(0, 0, 112, 37), cols=120, rows=46)
    body += pill(s[1], 270, 1010, 34) + phone(P("00-pair"), 255, 1070, 810, cover=fine_print(P("00-pair")))
    outs.append(render("02-setup", W, H, body, out_dir))
    # 03 the question: the agent waits in Herdr, answered on the phone
    q0 = last_rows_from(L("l2-question"), "Edit file", 18)
    body = top(c[2]) + inset(L("l2-question"), None, 380, 21, (26, q0, 112, 34), "Herdr · website") + phone(P("02-question"), 215, 905, 890)
    outs.append(render("03-answer", W, H, body, out_dir))
    # 04 by voice
    body = top(c[3]) + phone(P("04-voice-recording"), 120, 440, 1080)
    outs.append(render("04-voice", W, H, body, out_dir))
    # 05 a new agent in a Herdr workspace
    body = top(c[4]) + phone(P("08-new-sheet"), 120, 440, 1080)
    outs.append(render("05-new-agent", W, H, body, out_dir))
    # 06 back at the laptop: the agent the phone started, there in Herdr
    n0 = max(last_rows_from(L("l4-new"), "> ", 5), 0)
    n1 = min(last_rows_from(L("l4-new"), "esc to interrupt", 19) + 1, 34)
    body = top(c[5]) + inset(L("l4-new"), None, 380, 21, (26, n0, 112, max(n1, n0 + 8)), "Herdr · mobile") + phone(P("09-new-chat"), 215, 905, 890)
    outs.append(render("06-back-at-the-laptop", W, H, body, out_dir))
    # 07 the agent needs you: the lock screen (SHOTS_SLIDE7, or the run's), else the list by workspace
    real = slide7(lang)
    if lock and real:
        body = cap(html.escape(NOTIFY[lang]).replace("\n", "<br>"), 50, 150, size, 1220, align="center") + phone(real, 120, 440, 1080)
        outs.append(render("07-notification", W, H, body, out_dir))
    else:
        body = top(c[6]) + phone(P("10-list-after"), 120, 440, 1080)
        outs.append(render("07-workspaces", W, H, body, out_dir))
    # A contact sheet to look at them all at once.
    ims = [Image.open(o).convert("RGB").resize((330, 717), Image.LANCZOS) for o in outs]
    sheet = Image.new("RGB", (330 * len(ims) + 20 * (len(ims) + 1), 717 + 40), (200, 202, 208))
    for i, im in enumerate(ims):
        sheet.paste(im, (20 + i * 350, 20))
    sheet.save(os.path.join(STORE, "contact-%s.jpg" % lang), quality=85)


if __name__ == "__main__":
    what = os.environ.get("ONLY", "readme appstore")
    if "readme" in what:
        readme()
    if "appstore" in what:
        langs = [l for l in ("en", "ru") if os.path.exists(os.path.join(RAW, l, "phone", "10-list-after.png"))]
        # The same slide 7 in every language: the lock screen only when each has one.
        lock = all(slide7(l) for l in langs)
        if not lock:
            print("slide 7: no lock screen for %s, the list by workspace in every language"
                  % ", ".join(l for l in langs if not slide7(l)), file=sys.stderr)
        for lang in langs:
            appstore(lang, lock)
    shutil.rmtree(WORK, ignore_errors=True)
