# drive.py PROGRAM OUT [parts=whole,rest,checked,wide] [only=metal,opengl] [old=NAME:PROGRAM,...] : on GitHub's Mac, starts
# RustCord's demo with Metal and with OpenGL, uses it, measures it and takes pictures of what is really on the screen. Needs a
# program with the developer hooks (cargo build --release --features dev-hooks) and the helper "mac" (mac.m) beside this file.
# The table is OUT/summary.txt. "wide": a full-screen window on a made-up MacBook screen, with released versions (old=) beside it.
import json, os, struct, subprocess, sys, time, zlib

EXE, OUT = os.path.abspath(sys.argv[1]), os.path.abspath(sys.argv[2])
HERE = os.path.dirname(os.path.abspath(__file__))
os.makedirs(OUT, exist_ok=True)
def given(what, usual):
    return next((a[len(what) + 1:].split(',') for a in sys.argv if a.startswith(what + '=')), usual)


only = given('only', ['metal', 'opengl'])
parts = given('parts', ['whole', 'rest', 'checked', 'wide'])
old = [x.split(':', 1) for x in given('old', []) if ':' in x]
PREFS = dict(christmas_2026_seen=True, whats_new_seen='9.9.9', show_whats_new=False, badge_offered=True, login_warning_hidden=True,
             announce_updates=False, minimize_to_tray=False, experiments=dict(spam_warnings=True))
rows, began = [], time.time()


def note(*a):
    print('%5.1f' % (time.time() - began), *a, flush=True)


def run(*a, secs=30):
    try:
        r = subprocess.run([str(x) for x in a], capture_output=True, text=True, timeout=secs)
        return (r.stdout + r.stderr).strip()
    except subprocess.TimeoutExpired:
        return 'took too long: ' + str(a[0])


def mac(*a):
    said = run(HERE + '/mac', *a)
    if 'error' in said:
        note('mac', *a, '->', said)
    return said


def server_ms():
    # The window server's CPU time, which draws the windows onto the screen.
    t = run('sh', '-c', 'ps -axo time=,comm= | grep -i "/WindowServer$" | head -1').split()
    try:
        s = 0.0
        for part in t[0].split(':'):
            s = s * 60 + float(part)
        return s * 1000
    except (IndexError, ValueError):
        return 0.0


def png(path, w, h, rgba):
    raw = b''.join(b'\0' + rgba[y * w * 4:(y + 1) * w * 4] for y in range(h))
    chunk = lambda k, d: struct.pack('>I', len(d)) + k + d + struct.pack('>I', zlib.crc32(k + d))
    open(path, 'wb').write(b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', w, h, 8, 6, 0, 0, 0)) + chunk(b'IDAT', zlib.compress(raw, 3)) + chunk(b'IEND', b''))


class App:
    def __init__(self, name, args=(), view='guild:rust lounge/general', env=None, demo=True, exe=EXE):
        self.name, self.tmp = name, f'{HERE}/tmp-{name}'
        conf = self.tmp + '/config'
        os.makedirs(conf, exist_ok=True)
        json.dump(PREFS, open(conf + '/prefs.json', 'w'))
        e = dict(os.environ, RUSTCORD_DEV_INPUT='1', RUSTCORD_DEV_ZOOM='1', RUSTCORD_DEV_CONFIG=conf, TMPDIR=self.tmp + '/',
                 RUST_LOG='info,egui_metal=debug,egui_glow::painter=debug')
        if view:
            e['RUSTCORD_DEV_VIEW'] = view
        e.update(env or {})
        self.log = f'{OUT}/{name}.log'
        t = time.time()
        self.p = subprocess.Popen([exe] + (['--demo'] if demo else []) + list(args), env=e, stdout=open(self.log, 'w'), stderr=subprocess.STDOUT)
        while time.time() - t < 25 and self.alive() and not self.window():
            time.sleep(0.1)
        note(name, 'window after %.1f s:' % (time.time() - t), self.window())

    def alive(self):
        return self.p.poll() is None

    def windows(self):
        got = []
        for line in mac('windows', self.p.pid).splitlines():
            v = line.split()
            if len(v) == 7 and float(v[3]) > 200 and float(v[4]) > 100 and int(v[6]) >= 0:
                got.append([int(float(x)) for x in v])
        return sorted(got, key=lambda w: -w[3] * w[4])

    def window(self):
        w = self.windows()
        return w[0] if w else None

    def do(self, *lines):
        """Developer input, one line after the other. The pointer over the channel list has the app draw, and read them."""
        f = self.tmp + '/rustcord-dev-input.txt'
        for line in lines:
            open(f + '.new', 'w').write(line + '\n')
            os.rename(f + '.new', f)
            t, i, w = time.time(), 0, self.window()
            while os.path.exists(f) and time.time() - t < 6 and self.alive():
                if w:
                    mac('move', w[1] + 160, w[2] + 260 + 44 * (i % 4))
                    i += 1
                time.sleep(0.03)
            if os.path.exists(f):
                note(self.name, 'NOT READ:', line)
                os.remove(f)
                return False
            time.sleep(0.15)
        return True

    def usage(self):
        try:
            return [float(x) for x in mac('usage', self.p.pid).split()]
        except ValueError:
            return [0.0] * 5

    def measure(self, what, secs):
        a, s = self.usage(), server_ms()
        t = time.time()
        time.sleep(secs)
        b, s2, took = self.usage(), server_ms(), (time.time() - t) * 1000
        row = (self.name, what, '%.1f' % ((b[0] - a[0]) / took * 100), '%.1f' % ((s2 - s) / took * 100), '%.0f' % ((b[3] - a[3]) / took * 1000), '%.0f' % b[1], '%.0f' % b[2])
        rows.append(row)
        note('%s, %s: %s%% CPU, window server %s%%, %s wake-ups a second, %s MB now, %s MB at most' % row)

    def stir(self, secs):
        """The pointer moves over the window, so that frame after frame is drawn."""
        t, i, w = time.time(), 0, self.window()
        while w and time.time() - t < secs:
            mac('move', w[1] + 60 + 13 * (i % 60), w[2] + 120 + 7 * (i % 70))
            i += 1

    def shot(self, what, own=True):
        """What the screen shows of the window, and the frame the app says it drew."""
        for i, w in enumerate(self.windows()[:3]):
            if not w[5]:
                continue
            said = run('screencapture', '-x', '-o', f'-l{w[0]}', f'{OUT}/{self.name}-{what}{"" if i == 0 else "-" + str(i)}.png')
            if said:
                note('screencapture:', said)
        raw = self.tmp + '/shot.raw'
        if own and self.do('shot ' + raw):
            t = time.time()
            while not os.path.exists(raw) and time.time() - t < 4:
                w = self.window()
                if w:
                    mac('move', w[1] + 160, w[2] + 260 + 44 * int(time.time() * 10 % 4))
                time.sleep(0.05)
            time.sleep(0.1)
            if os.path.exists(raw):
                d = open(raw, 'rb').read()
                w, h = struct.unpack('<II', d[:8])
                if len(d) == 8 + w * h * 4:
                    png(f'{OUT}/{self.name}-{what}-own.png', w, h, d[8:])
                os.remove(raw)
            else:
                note(self.name, what, 'gave no frame of its own')

    def memory(self, what):
        open(f'{OUT}/{self.name}-{what}-footprint.txt', 'w').write(run('sudo', 'footprint', '-p', self.p.pid, secs=60))
        open(f'{OUT}/{self.name}-{what}-vmmap.txt', 'w').write(run('sudo', 'vmmap', '-summary', self.p.pid, secs=60))

    def quit(self):
        code = self.p.poll()
        if code is None:
            self.p.terminate()
            try:
                self.p.wait(8)
            except subprocess.TimeoutExpired:
                note(self.name, 'DID NOT END')
                self.p.kill()
        else:
            note(self.name, 'WAS GONE, code', code)
        text = open(self.log, errors='replace').read()
        for line in text.splitlines():
            if any(k in line for k in ('panicked', 'WARN', 'ERROR', 'graphics', 'opengl renderer', 'Metal', 'MTL', 'CoreAnimation')):
                note('   ', self.name, 'log:', line[:260])


def whole(name, args):
    a = App(name, args)
    time.sleep(10)
    a.memory('start')
    a.measure('a channel, idle', 8)
    a.shot('start')
    w = a.window() or [0, 0, 0, 1280, 800]
    if a.do(f'wheel {w[3] // 2} {w[4] // 2} 60 8'):
        a.measure('scrolling', 7)
    time.sleep(2)

    # Another size, many in a row, and the first again.
    mac('size', a.p.pid, 1000, 640)
    time.sleep(0.12)
    a.shot('smaller-at-once', own=False)
    time.sleep(1)
    a.shot('smaller')
    before = a.usage()
    for i in range(40):
        mac('size', a.p.pid, 1000 + 7 * i, 640 + 4 * i)
    after = a.usage()
    note(name, '40 sizes took', round(after[0] - before[0]), 'ms of CPU')
    a.shot('sizes', own=False)
    mac('size', a.p.pid, w[3], w[4])
    time.sleep(1)
    a.shot('size-again')
    a.measure('after the sizes', 4)

    # Not to be seen: minimized, behind another window, hidden.
    mac('minimize', a.p.pid, 1)
    time.sleep(3)
    a.measure('minimized', 6)
    mac('minimize', a.p.pid, 0)
    time.sleep(1.2)
    a.shot('minimized-back')
    w = a.window() or w
    cover = subprocess.Popen([HERE + '/mac', 'cover', str(w[1] - 40), str(w[2] - 40), str(w[3] + 80), str(w[4] + 80), '11'])
    time.sleep(3)
    a.measure('covered', 6)
    cover.wait()
    time.sleep(0.6)
    a.shot('covered-back')
    mac('hide', a.p.pid, 1)
    time.sleep(3)
    a.measure('hidden', 6)
    a.memory('hidden')
    mac('hide', a.p.pid, 0)
    time.sleep(1.2)
    a.shot('hidden-back')

    mac('full', a.p.pid, 1)
    time.sleep(3)
    a.shot('full')
    a.measure('full screen', 4)
    mac('full', a.p.pid, 0)
    time.sleep(3)
    a.shot('full-back')
    # Another channel, with pictures.
    a.do('key ctrl+K', 'text links', 'key Enter')
    time.sleep(6)
    a.shot('links')
    a.measure('another channel', 5)
    a.memory('end')
    a.quit()


def rest(name, args):
    call = dict(RUSTCORD_DEV_CALL='connected', RUSTCORD_DEV_STREAM='1920x1080@60')
    a = App(name + '-stream', args, view='guild:rust lounge/hangout', env=call)
    time.sleep(8)
    a.measure('a stream, 1080p60', 8)
    a.shot('stream')
    a.quit()
    a = App(name + '-popout', args, view='guild:rust lounge/hangout', env=dict(call, RUSTCORD_DEV_POPOUT='1'))
    time.sleep(8)
    note(name, 'windows:', a.windows())
    a.shot('popout')
    a.measure('a stream in its own window', 5)
    a.quit()
    # Discord's login page: a web page inside the window.
    a = App(name + '-login', args, view=None, demo=False)
    time.sleep(12)
    a.shot('login', own=False)
    mac('size', a.p.pid, 1000, 700)
    time.sleep(1.5)
    a.shot('login-smaller', own=False)
    a.measure('login page', 4)
    a.quit()


def wide(name, args, exe=EXE):
    # As large as it gets: the whole of a MacBook's screen.
    a = App('wide-' + name, args, view=None, exe=exe)
    time.sleep(9)
    a.stir(2)
    a.measure('a window', 4)
    mac('full', a.p.pid, 1)
    time.sleep(3.5)
    a.stir(3)
    a.measure('full screen', 5)
    a.shot('full', own=False)
    a.memory('full')
    a.quit()


def tries(what, f, *a):
    try:
        f(*a)
    except Exception as e:  # The rest is still worth having.
        note(what, 'STOPPED:', repr(e))


def table():
    text = ['%-16s %-28s %8s %8s %9s %7s %7s' % ('', '', 'CPU %', 'server %', 'wake-ups', 'MB', 'MB max')]
    text += ['%-16s %-28s %8s %8s %9s %7s %7s' % r for r in rows]
    open(OUT + '/summary.txt', 'w').write('\n'.join(text) + '\n')
    return '\n'.join(text)


note(run('sw_vers', '-productVersion'), mac('screen'))
modes = dict(metal=[], opengl=['--opengl'])
for name in only:
    if 'whole' in parts:
        tries(name, whole, name, modes[name])
    if 'rest' in parts:
        tries(name, rest, name, modes[name])
    table()
if 'metal' in only and 'checked' in parts:
    # Metal's own checks, over the whole app.
    a = App('checked', env=dict(MTL_DEBUG_LAYER='1', MTL_DEBUG_LAYER_ERROR_MODE='nslog', MTL_DEBUG_LAYER_WARNING_MODE='nslog', RUSTCORD_DEV_CALL='connected', RUSTCORD_DEV_STREAM='1280x720@30'))
    time.sleep(6)
    a.do('wheel 640 400 60 4')
    for i in range(15):
        mac('size', a.p.pid, 1000 + 9 * i, 640 + 5 * i)
    time.sleep(4)
    a.quit()
    table()
if 'wide' in parts:
    screen = subprocess.Popen([HERE + '/mac', 'display', '1512', '982', '1500'], stdout=open(OUT + '/display.txt', 'w'), stderr=subprocess.STDOUT)
    time.sleep(6)
    note(open(OUT + '/display.txt').read().strip().replace('\n', '; '), '|', mac('screen'))
    for name, exe in old:
        tries(name, wide, name, [], exe)
        table()
    for name in only:
        tries(name, wide, name, modes[name])
        table()
    if 'metal' in only and 'whole' in parts:
        tries('metal2x', whole, 'metal2x', [])
    screen.terminate()
print(table())
