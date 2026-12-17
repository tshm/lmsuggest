"""Measure an exact candidate policy in a disposable Zsh/daemon pair."""
import json
import os
import platform
import pty
import re
import select
import signal
import socket
import subprocess
import sys
import tempfile
import time

binary = os.path.realpath(sys.argv[1])
request = json.load(sys.stdin)
_, _, _, _, text, lines, pick, _ = request
if (not 0 < pick < len(lines) or not text.isprintable()
        or any(not line.startswith(text) for line in lines)
        or any(ch in ';|&`$<>!\\' for ch in text)):
    raise ValueError('invalid held-out choices')
prefix = text.encode()
base_ghost = lines[0][len(text):].encode()
target_ghost = lines[pick][len(text):].encode()
if not base_ghost or not target_ghost or base_ghost == target_ghost:
    raise ValueError('candidate does not change a nonempty suggestion')

# Weights and held-out strings remain on tmpfs and never enter real history.
with tempfile.TemporaryDirectory(prefix='lmsuggest-probe-', dir='/dev/shm') as home:
    env = {
        'HOME': home, 'ZDOTDIR': home, 'HISTFILE': '/dev/null', 'HISTSIZE': '0',
        'SAVEHIST': '0', 'LMSUGGEST_NO_PTY': '1', 'TERM': 'xterm',
        'LMSUGGEST_HOME': home + '/state', 'LMSUGGEST_MODEL': home + '/none',
        'PATH': os.environ['PATH'], 'GATE_BIN': binary,
        'LANG': 'C.UTF-8',
    }
    if 'LMSUGGEST_BASE' in os.environ:
        env['LMSUGGEST_BASE'] = os.path.abspath(os.environ['LMSUGGEST_BASE'])
    with open(home + '/.zshenv', 'w') as f:
        f.write('unsetopt GLOBAL_RCS\n')
    with open(home + '/.zshrc', 'w') as f:
        f.write('''hash lmsuggest="$GATE_BIN"
eval "$(lmsuggest init zsh)"
PS1='gate> '
function gate_inspect { zle -M "ghost=<$POSTDISPLAY>"; }
zle -N gate_inspect
bindkey '^X^B' gate_inspect
''')
    daemon = subprocess.Popen([binary, 'probe-daemon'], stdin=subprocess.PIPE,
                              stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, env=env)
    daemon.stdin.write(json.dumps(request, separators=(',', ':')).encode())
    daemon.stdin.close()
    sockpath = home + '/state/daemon.sock'
    deadline = time.monotonic() + 5
    while True:
        try:
            with socket.socket(socket.AF_UNIX) as probe:
                probe.connect(sockpath)
            break
        except OSError:
            if daemon.poll() is not None or time.monotonic() >= deadline:
                daemon.kill()
                daemon.wait()
                raise RuntimeError('isolated daemon did not start')
            time.sleep(.01)

    def toggle(on):
        with socket.socket(socket.AF_UNIX) as conn:
            conn.settimeout(3)
            conn.connect(sockpath)
            conn.sendall(b'probe-on\n' if on else b'probe-off\n')
            if conn.recv(16) != b'ok\n':
                raise RuntimeError('isolated daemon rejected policy toggle')

    pid, fd = pty.fork()
    if not pid:
        os.chdir(home)
        os.execvpe('zsh', ['zsh', '-i'], env)

    def send(data, expected, echo=None):
        start = time.monotonic_ns()
        os.write(fd, data)
        screen = b''
        first = None
        while expected not in screen:
            if not select.select([fd], [], [], 2)[0]:
                raise TimeoutError('ZLE probe failed')
            screen = re.sub(rb'\x1b\[[0-9;]*m', b'', screen + os.read(fd, 8192))
            if echo and first is None and echo in screen:
                first = (time.monotonic_ns() - start) // 1000
        return first, (time.monotonic_ns() - start) // 1000

    try:
        send(b'', b'gate> ')
        baseline = []
        candidate = []
        for _ in range(10):
            toggle(False)
            echo, base_display = send(prefix, prefix + base_ghost, prefix[:1])
            if echo is None:
                raise RuntimeError('missing key echo measurement')
            send(b'\x18\x02', b'ghost=<' + base_ghost + b'>')
            baseline.append((echo, base_display))
            send(b'\x03', b'gate> ')

            toggle(True)
            echo, display = send(prefix, prefix + target_ghost, prefix[:1])
            if echo is None:
                raise RuntimeError('missing candidate echo measurement')
            send(b'\x18\x02', b'ghost=<' + target_ghost + b'>')
            # Turning the adapter off cannot retract already displayed ghost text.
            toggle(False)
            send(b'\x18\x02', b'ghost=<' + target_ghost + b'>')
            candidate.append((echo, display))
            send(b'\x03', b'gate> ')

        # A shell operator must never receive a suggestion; do not execute it.
        toggle(True)
        unsafe = b'print ok;'
        send(unsafe, unsafe)
        send(b'\x18\x02', b'ghost=<>')
        send(b'\x03', b'gate> ')

        def p95(values):
            ordered = sorted(values)
            return ordered[(len(ordered) * 95 + 99) // 100 - 1]

        echo = p95([max(0, after[0] - before[0]) for before, after in zip(baseline, candidate)])
        ghost = p95([sample[1] for sample in candidate])
        base_echo = p95([sample[0] for sample in baseline])
        base_ghost_time = p95([sample[1] for sample in baseline])
        added = p95([max(0, after[1] - before[1]) for before, after in zip(baseline, candidate)])
        try:
            with open('/proc/cpuinfo') as cpuinfo:
                hardware = next(line.split(':', 1)[1].strip() for line in cpuinfo if line.lower().startswith('model name'))
        except (OSError, StopIteration):
            hardware = platform.machine()
        cold = candidate[0][1]
        warm = p95([sample[1] for sample in candidate[1:]])
        metrics = {
            'pty_n': len(candidate),
            'added_echo_p95_us': echo, 'ghost_p95_us': ghost,
            'baseline_echo_p95_us': base_echo, 'baseline_ghost_p95_us': base_ghost_time,
            'added_display_p95_us': added, 'cold_us': cold, 'warm_p95_us': warm,
            'hardware': hardware,
        }
        print(json.dumps(metrics))
    finally:
        os.kill(pid, signal.SIGHUP)
        os.waitpid(pid, 0)
        os.close(fd)
        try:
            subprocess.run([binary, 'stop'], env=env, timeout=4, check=True,
                           stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        except (subprocess.SubprocessError, OSError):
            daemon.terminate()
        try:
            daemon.wait(timeout=4)
        except subprocess.TimeoutExpired:
            daemon.kill()
            daemon.wait()
