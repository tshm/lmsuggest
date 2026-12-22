"""Opt-in PTY benchmark, using real GGUFs and llama-server slot logs (b12977)."""
import argparse
import math
import os
import signal
import statistics
import subprocess
import tempfile
import time
from pathlib import Path

from shell import BIN, Shell, cli, inspect


def timed(shell, keys, visible):
    start = time.monotonic_ns()
    shell.type(keys)
    shell.wait_for(visible)
    return (time.monotonic_ns() - start) / 1e6


def summary(samples):
    return f'{statistics.median(samples):.2f}/{sorted(samples)[math.ceil(.95 * len(samples)) - 1]:.2f}'


def measure(root, workspace, model, ahead, select, trials, baseline):
    # Only the benchmark daemon uses this executable. No proxy on the inference path.
    server = root / 'server'
    server.write_text('#!/bin/sh\necho $$ > "$HOME/pid"\nexec "$ENGINE" "$@" --log-file "$HOME/slots"\n')
    server.chmod(0o700)
    env = {k: v for k, v in os.environ.items()
           if not k.startswith(('LMSUGGEST_', 'LLAMA_ARG_', 'GIT_', 'HIST', 'SAVEHIST'))}
    env.update(HOME=str(root), ZDOTDIR=str(root), TERM='xterm-256color',
               PATH=f'{BIN.parent}:{env["PATH"]}', LMSUGGEST_HOME=str(root / 'state'),
               ENGINE=os.environ.get('LMSUGGEST_LLAMA_SERVER', 'llama-server'),
               LMSUGGEST_LLAMA_SERVER=str(server), LMSUGGEST_MODEL=str(model),
               LLAMA_ARG_THREADS='4', LLAMA_ARG_N_GPU_LAYERS='0', LMSUGGEST_NO_PTY='1',
               LMSUGGEST_LOOKAHEAD=str(int(ahead)), LMSUGGEST_SELECT=str(int(select)), LMSUGGEST_STATS='1')
    if not (workspace / '.git').exists():
        subprocess.run(['git', 'init', '-q'], cwd=workspace, env=env, check=True)
    (root / '.zshenv').write_text('unsetopt GLOBAL_RCS\n')
    (root / 'history').write_text('print amber-item\nprint cobalt-item\nprint cobalt-item\n')
    (root / '.zshrc').write_text('''HISTFILE=$HOME/history
eval "$(lmsuggest init zsh)"
PROMPT='AS> '
function inspect_line { zle -M "buffer=<$BUFFER> ghost=<$POSTDISPLAY>"; }
zle -N inspect_line
bindkey '^X^B' inspect_line
''')
    print(model.name, f'lookahead={int(ahead)} select={int(select)} n={trials}', flush=True)
    shell = None
    try:
        for phase in ('cold', 'warm'):
            check = subprocess.check_output([BIN, 'check-llm'], env=env, timeout=70)
            print(phase, check.decode().strip())
        shell = Shell(env, workspace)
        echoes, displays, spaces, boundary = [], [], [], []
        calls = overdue = 0
        with (root / 'slots').open('rb') as log:
            warmup = log.read()
            if warmup.count(b'processing task,') != 2 or warmup.count(b'stop processing:') != 2:
                raise RuntimeError('cannot identify both warm-up calls in llama-server slot log')

            def deadline():
                # Single slot. Count each unfinished task once, at its first missed edit.
                nonlocal calls, overdue
                events = log.read()
                calls += events.count(b'processing task,')
                overdue += events.rfind(b'processing task,') > events.rfind(b'stop processing:')

            for i in range(trials):
                # Probe reuse on a history miss. Never accept or submit generated text.
                shell.run('\x15git diff')
                time.sleep(.05 if i % 2 == 0 else .5)
                deadline()
                shell.type(b'git sta')
                shell.wait_for(b'git sta')
                time.sleep(.04)
                deadline()
                shell.run('\x15true')
                time.sleep(.04)
                deadline()
                echoes.append(timed(shell, b'z', b'z'))
                displays.append(timed(shell, b'\x15print', b'cobalt-item'))
                # Cross a predicted word boundary after a short or long lead.
                time.sleep(.2 if i % 2 == 0 else .75)
                deadline()
                start = time.monotonic_ns()
                shell.type(b' ')
                shell.wait_for(b' ')
                spaces.append((time.monotonic_ns() - start) / 1e6)
                # Either ranked choice ends in -item. Abstention has no display time.
                try:
                    shell.wait_for(b'-item', timeout=1)
                except AssertionError:
                    inspect(shell, b'buffer=<print > ghost=<>')
                else:
                    boundary.append((time.monotonic_ns() - start) / 1e6)
                deadline()
            shell.run('\x15:')  # flush opt-in display stats
        shown = {}
        for row in cli(env, 'stats').stdout.decode().splitlines()[1:]:
            source, count, *_ = row.split('\t')
            shown[source] = int(count)

        def added(series, index):
            if baseline is None:
                return 'reference'
            return summary([a - b for a, b in zip(series, baseline[index])])

        print(f'median/p95 ms: echo={summary(echoes)} added={added(echoes, 0)} display={summary(displays)} '
              f'space={summary(spaces)} added_space={added(spaces, 1)} '
              f'boundary={summary(boundary) if boundary else "NA"} visible={len(boundary)}/{trials} '
              f'calls={calls} in_flight_at_edit={overdue} lookahead_shown={shown.get("lookahead", 0)}/{trials} '
              f'selected_shown={shown.get("selected", 0)}/{trials}', flush=True)

        if ahead:
            print(subprocess.check_output([BIN, 'stats', '--lookahead'], env=env).decode().strip(), flush=True)
        # Force a delayed alternative even in the control, where a fast hit alone
        # never requests inference. The separate check-llm request drains the worker.
        def drain():
            subprocess.run([BIN, 'check-llm'], env=env, check=True, timeout=70, stdout=subprocess.DEVNULL)

        drain()
        pid = int((root / 'pid').read_text())
        if os.fsencode(root / 'state') + b'/model-' not in Path(f'/proc/{pid}/cmdline').read_bytes():
            raise RuntimeError('not the private llama-server')
        with (root / 'slots').open('rb') as log:
            log.seek(0, os.SEEK_END)
            os.kill(pid, signal.SIGSTOP)
            try:
                shell.type(b'print ')
                shell.wait_for(b'cobalt-item')
                shell.type(b'\x18\x0c')
                time.sleep(.1)
                inspect(shell, b'buffer=<print > ghost=<cobalt-item>')
            finally:
                os.kill(pid, signal.SIGCONT)
            drain()
            trace = log.read()
            if trace.count(b'processing task,') != 2 or trace.count(b'total time =') != 2:
                raise RuntimeError('missing completed alternative or barrier; stability unmeasured')
        inspect(shell, b'buffer=<print > ghost=<cobalt-item>')

        def cross_edit(trigger, edit, buffer, suffix, before=None):
            expected = b'buffer=<' + buffer + b'> ghost=<' + suffix + b'>'
            with (root / 'slots').open('rb') as log:
                log.seek(0, os.SEEK_END)
                shell.type(trigger)
                if before:
                    shell.wait_for(before)  # consume the pre-space redraw before timing the next one
                end = time.monotonic() + 4
                trace = b''
                while b'processing task,' not in trace and time.monotonic() < end:
                    time.sleep(.005)
                    trace += log.read()
                os.kill(pid, signal.SIGSTOP)
                try:
                    if b'processing task,' not in trace or b'stop processing:' in trace + log.read():
                        raise RuntimeError('no in-flight request; stale edit unmeasured')
                    shell.type(edit)
                    shell.wait_for(suffix)
                    inspect(shell, expected)
                finally:
                    os.kill(pid, signal.SIGCONT)
                drain()
            inspect(shell, expected)

        shell.type(b'\x15print c')
        shell.wait_for(b'obalt-item')
        cross_edit(b'\x18\x0c', b'\x15print a', b'print a', b'mber-item')
        if select:
            # A prepared selection that finishes after the space must not replace fast.
            cross_edit(b'\x15print', b' ', b'print ', b'cobalt-item', before=b'cobalt-item')
            print('late selector across word boundary: PASS', flush=True)
        print('stopped input, delayed alternative and stale edit: PASS', flush=True)
        return echoes, spaces
    finally:
        if shell:
            shell.close()
        cli(env, 'stop')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('terllm', type=Path)
    parser.add_argument('chatml', type=Path)
    parser.add_argument('--trials', type=int, default=20)
    args = parser.parse_args()
    terllm, chatml = args.terllm.absolute(), args.chatml.absolute()
    if (args.trials < 2 or not terllm.name.startswith('terllm-') or chatml.name.startswith('terllm-')
            or chatml.resolve(strict=True).name.startswith('terllm-') or terllm.samefile(chatml)):
        parser.error('expected distinct terllm-*.gguf and ChatML weights and at least two trials')
    with tempfile.TemporaryDirectory() as workspace:
        for model in (terllm, chatml):
            baseline = None
            for ahead, select in [(False, False), (True, False), (False, True), (True, True)]:
                if select and model == terllm:
                    continue
                with tempfile.TemporaryDirectory() as directory:
                    samples = measure(Path(directory), Path(workspace), model, ahead, select, args.trials, baseline)
                    if baseline is None:
                        baseline = samples


if __name__ == '__main__':
    main()
