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


def measure(root, model, ahead, select, trials, baseline):
    # Only the benchmark daemon uses this executable. No proxy on the inference path.
    server = root / 'server'
    server.write_text('#!/bin/sh\necho $$ > "$HOME/pid"\nexec "$ENGINE" "$@" --log-file "$HOME/slots"\n')
    server.chmod(0o700)
    env = {k: v for k, v in os.environ.items() if not k.startswith(('LMSUGGEST_', 'LLAMA_ARG_'))}
    env.update(HOME=str(root), ZDOTDIR=str(root), TERM='xterm-256color',
               PATH=f'{BIN.parent}:{env["PATH"]}', LMSUGGEST_HOME=str(root / 'state'),
               ENGINE=os.environ.get('LMSUGGEST_LLAMA_SERVER', 'llama-server'),
               LMSUGGEST_LLAMA_SERVER=str(server), LMSUGGEST_MODEL=str(model),
               LLAMA_ARG_THREADS='4', LLAMA_ARG_N_GPU_LAYERS='0', LMSUGGEST_NO_PTY='1',
               LMSUGGEST_LOOKAHEAD=str(int(ahead)), LMSUGGEST_SELECT=str(int(select)), LMSUGGEST_STATS='1')
    subprocess.run(['git', 'init', '-q'], cwd=root, env=env, check=True)
    (root / '.zshenv').write_text('unsetopt GLOBAL_RCS\n')
    (root / 'history').write_text('print amber\nprint cobalt\nprint cobalt\n')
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
        shell = Shell(env, root)
        echoes, displays = [], []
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
                displays.append(timed(shell, b'\x15print', b'cobalt'))
                # Cross a predicted word boundary after a short or long lead.
                time.sleep(.2 if i % 2 == 0 else .75)
                deadline()
                shell.type(b' ')
                time.sleep(.04)
                deadline()
            shell.run('\x15:')  # flush opt-in display stats
        shown = {}
        for row in cli(env, 'stats').stdout.decode().splitlines()[1:]:
            source, count, *_ = row.split('\t')
            shown[source] = int(count)
        delta = summary([a - b for a, b in zip(echoes, baseline)]) if baseline else 'reference'
        print(f'median/p95 ms: echo={summary(echoes)} added={delta} display={summary(displays)} '
              f'calls={calls} in_flight_at_edit={overdue} lookahead_shown={shown.get("lookahead", 0)}/{trials} '
              f'selected_shown={shown.get("selected", 0)}/{trials}', flush=True)

        # Freeze only this private server across a word boundary, then drain it.
        pid = int((root / 'pid').read_text())
        assert (root / 'state').as_posix().encode() + b'/model-' in Path(f'/proc/{pid}/cmdline').read_bytes()
        os.kill(pid, signal.SIGSTOP)
        try:
            shell.type(b'print')
            shell.wait_for(b'cobalt')
            time.sleep(.2)
            shell.type(b' ')
            time.sleep(.04)
            inspect(shell, b'buffer=<print > ghost=<cobalt>')
        finally:
            os.kill(pid, signal.SIGCONT)
        subprocess.run([BIN, 'check-llm'], env=env, check=True, timeout=70, stdout=subprocess.DEVNULL)
        inspect(shell, b'buffer=<print > ghost=<cobalt>')
        print('stopped input and stable display: PASS', flush=True)
        return echoes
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
    if args.trials < 2 or not args.terllm.name.startswith('terllm-') or args.chatml.name.startswith('terllm-'):
        parser.error('expected terllm-*.gguf, a ChatML GGUF and at least two trials')
    for model in (args.terllm, args.chatml):
        baseline = None
        for ahead, select in [(False, False), (True, False), (False, True), (True, True)]:
            if select and model == args.terllm:
                continue
            with tempfile.TemporaryDirectory() as directory:
                samples = measure(Path(directory), model.resolve(strict=True), ahead, select, args.trials, baseline)
                if baseline is None:
                    baseline = samples


if __name__ == '__main__':
    main()
