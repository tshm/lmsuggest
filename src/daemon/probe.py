"""Measure the real ZLE path in an isolated shell. No personal inputs or history."""
import os
import pty
import re
import select
import signal
import subprocess
import sys
import tempfile
import time

binary = sys.argv[1]
with tempfile.TemporaryDirectory() as home:
    env = dict(HOME=home, ZDOTDIR=home, LMSUGGEST_NO_PTY='1', TERM='xterm',
               LMSUGGEST_HOME=home+'/state', LMSUGGEST_MODEL=home+'/none',
               GATE_BIN=os.path.dirname(binary), PATH=os.environ['PATH'])
    with open(home+'/.zshenv', 'w') as f:
        f.write('unsetopt GLOBAL_RCS\nexport PATH="$GATE_BIN:$PATH"\n')
    with open(home+'/.zshrc', 'w') as f:
        f.write('''eval "$(lmsuggest init zsh)"
PS1='gate> '
function gate_inspect { zle -M "ghost=<$POSTDISPLAY>"; }
zle -N gate_inspect
bindkey '^X^B' gate_inspect
''')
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
        for cmd in [b'print older', b'print leader', b'print leader', b'print ok; true']:
            send(cmd+b'\r', b'gate> ')
        samples = []
        for _ in range(10):
            samples.append(send(b'print ', b'leader', b'print'))
            send(b'\x18\x02', b'ghost=<leader>')
            send(b'\x15\r', b'gate> ')
        send(b'print ok', b'print ok')
        send(b'\x18\x02', b'ghost=<>')
        print(max(t[0] for t in samples), max(t[1] for t in samples))
    finally:
        os.kill(pid, signal.SIGHUP)
        os.waitpid(pid, 0)
        os.close(fd)
        subprocess.run([binary, 'stop'], env=env, timeout=4, check=True)
