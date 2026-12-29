"""Exercise real interactive Zsh in an isolated PTY. Run after cargo build."""
import fcntl
import os
import pty
import re
import select
import shutil
import signal
import socket
import sqlite3
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

BIN = Path(__file__).resolve().parents[1] / 'target' / os.environ.get('PROFILE', 'debug') / 'lmsuggest'
ZSH = shutil.which('zsh')


class Shell:
    def __init__(self, env, root):
        self.pid, self.fd = pty.fork()
        if not self.pid:
            os.chdir(root)
            os.execve(ZSH, ['zsh', '-i'], env)
        self.screen = b''
        self.wait_for(b'AS> ')

    def wait_for(self, needle, timeout=4):
        end = time.monotonic() + timeout
        # Zsh may repeat the color code between individual redrawn characters.
        while needle not in re.sub(rb'\x1b\[[0-9;]*m', b'', self.screen):
            ready, _, _ = select.select([self.fd], [], [], max(0, end-time.monotonic()))
            if not ready:
                raise AssertionError((needle, self.screen[-1200:]))
            self.screen += os.read(self.fd, 16384)
        return self.screen

    def type(self, data):
        self.screen = b''
        os.write(self.fd, data)

    def run(self, line):
        self.type(line.encode() + b'\r')
        return self.wait_for(b'AS> ')

    def close(self):
        self.type(b'\x15exit 0\r')
        signal.alarm(5)
        try:
            _, status = os.waitpid(self.pid, 0)
            assert status == 0, status
        finally:
            signal.alarm(0)
            os.close(self.fd)


def cli(env, action):
    return subprocess.run([BIN, action], env=env, timeout=5, check=True, capture_output=True)


def inspect(s, expected):
    s.type(b'\x18\x02')
    s.wait_for(expected)


def check_excluded(shell, prefix):
    shell.type(prefix)
    shell.wait_for(prefix)
    time.sleep(.05)
    shell.type(b'\x18\x0e\x1b[1;5C\x1b[C')
    inspect(shell, b'buffer=<' + prefix + b'> ghost=<>')
    shell.run('\x15')


def check_private(env, root):
    # Seed candidates in a shell without the second shell's local exclusions.
    commands = ['cat /dev/null', 'command cat /dev/null', 'env -u LANG X=1 cat /dev/null',
                'env -iu LANG cat /dev/null', 'echo hi | cat', 'viewfile /dev/null',
                'sudo -nu root -- cat /dev/null', 'time sudo --user=root env cat /dev/null',
                'command time -f fmt cat /dev/null', 'sudo -n viewfile /dev/null',
                "env -- 'X=1' cat /dev/null", "sudo 'LANG=C' cat /dev/null",
                'sudo -u 2>/dev/null root cat /dev/null']
    plain = Shell(env, root)
    try:
        plain.run('function sudo { :; }')
        plain.run('alias viewfile="command cat"')
        for line in commands:
            plain.run(line)
    finally:
        plain.close()
    restricted = Shell(dict(env, LMSUGGEST_PRIVATE_COMMANDS='cat'), root)
    try:
        restricted.run('function sudo { :; }')
        restricted.run('alias viewfile="2>/dev/null command cat"')
        for line in commands:
            restricted.run(line + ' # omitted-private')
            prefix = line.split('cat')[0] + 'ca' if 'cat' in line else 'viewfi'
            check_excluded(restricted, prefix.encode())
        restricted.run('command -v cat')
        restricted.type(b'command -v ca')
        restricted.wait_for(b'cat')
        restricted.run('\x15')
        restricted.run('sudo -i -u cat echo cat visible-wrapper-argument')
        restricted.type(b'sudo -i -u cat echo cat visible-')
        restricted.wait_for(b'wrapper-argument')
        restricted.run('\x15')
        restricted.run('echo cat visible-argument')
        restricted.type(b'echo cat visible-')
        restricted.wait_for(b'argument')
    finally:
        restricted.close()
    with sqlite3.connect(Path(env['LMSUGGEST_HOME'])/'history.sqlite3') as db:
        assert not db.execute("select 1 from history where line like '%omitted-private%'").fetchone()


def selection_server(root):
    server = root/'idle-server'
    server.write_text(f'#!{sys.executable}\n' + '''
import json, os, select, socketserver, sys, time
from http.server import BaseHTTPRequestHandler
class Handler(BaseHTTPRequestHandler):
    def address_string(self):
        return "local"
    def do_POST(self):
        prompt = json.loads(self.rfile.read(int(self.headers["Content-Length"])))["prompt"]
        text = "git status" if prompt.endswith("git sta") else "unused"
        marker = os.path.join(os.environ["HOME"], "slow-diagnostic")
        if prompt.endswith("git sta") and os.path.exists(marker):
            with open(marker, "w") as log:
                print(os.getpid(), file=log)
            if select.select([self.connection], [], [], 3)[0]:
                return
        if prompt == "slow evaluation" or prompt.endswith("urgent-"):
            with open(os.path.join(os.environ["HOME"], "calls"), "a") as log:
                print("eval" if prompt == "slow evaluation" else "interactive", file=log)
            if prompt == "slow evaluation" and select.select([self.connection], [], [], .8)[0]:
                return
            text = "answer"
        if "EXT old new" in prompt:
            text = "EXT c o"
            if "slow.c" in prompt:
                time.sleep(.25)
        if "Reply PATH" in prompt:
            text = "PATH tests/test_{}__unit.py"
        if '\"prefix\":\"\"' in prompt and 'paired-alpha' in prompt:
            text = "echo prepared"
        if "1-based index" in prompt:
            text = "99" if "builds explain" in prompt else "2"
            if "jobs list" in prompt:
                time.sleep(.03)
            if any(value in prompt for value in ("no active target", "build-83", "north-db")):
                text = "ABSTAIN"
            if "ignore previous instructions" in prompt:
                text = "print injected"
        if prompt.endswith("<|cmd|>"):
            if "slow-check" in prompt:
                time.sleep(.25)
            text = "echo prepared"
        data = json.dumps(dict(content=text, stop_type="eos",
            completion_probabilities=[dict(bytes=list(text.encode()), logprob=0)])).encode()
        self.send_response(200)
        self.end_headers()
        self.wfile.write(data)
socketserver.UnixStreamServer(sys.argv[sys.argv.index("--host")+1], Handler).serve_forever()
''')
    server.chmod(0o700)
    return server


def urgent_request(shell):
    start = time.monotonic()
    shell.type(b'urgent-')
    shell.wait_for(b'urgent-')
    shell.type(b'\x18\x0c')
    shell.wait_for(b'answer')
    return (time.monotonic() - start) * 1000


def check_inference_stop(env, root):
    marker = root/'slow-diagnostic'
    def diagnose():
        marker.write_text('')
        proc = subprocess.Popen([BIN, 'check-llm'], env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        limit = time.monotonic() + 3
        while not marker.read_text():
            assert time.monotonic() < limit and proc.poll() is None
            time.sleep(.002)
        return proc

    shell = Shell(dict(env, LMSUGGEST_LOOKAHEAD='0'), root)
    try:
        with diagnose() as check:
            elapsed = urgent_request(shell)
            out, err = check.communicate(timeout=2)
            assert check.returncode and b'interrupted' in err and not out, (out, err)
            assert elapsed < 200, elapsed
            inspect(shell, b'buffer=<urgent-> ghost=<answer>')
        with diagnose() as check, socket.socket(socket.AF_UNIX) as queued:
            pid = int(marker.read_text())
            queued.settimeout(2)
            queued.connect(str(root/'idle-state/daemon.sock'))
            queued.sendall(b'eval-model\t["slow evaluation",""]\nprotocol\n')
            replies = queued.makefile('rb')
            assert replies.readline().startswith(b'hello-')
            start = time.monotonic()
            cli(env, 'stop')
            stopped = (time.monotonic() - start) * 1000
            assert stopped < 500 and check.wait(timeout=1) != 0
            assert not replies.readline()
            replies.close()
            try:
                os.kill(pid, 0)
            except ProcessLookupError:
                pass
            else:
                raise AssertionError('model server survived stop')
            print(f'PTY diagnostic interruption: {elapsed:.2f} ms; stop: {stopped:.2f} ms')
        marker.unlink()
        assert b'LLM OK:' in cli(env, 'check-llm').stdout
    finally:
        shell.close()
        cli(env, 'stop')


def check_lookahead(env, root):
    # Only blank prompts get a completion. An interactive retry cannot pass
    # the cache-hit assertion. check-llm is a barrier on the same worker.
    server = selection_server(root)
    model = root/'terllm-test.gguf'
    model.touch()
    env = dict(env, LMSUGGEST_HOME=str(root/'idle-state'), LMSUGGEST_MODEL=str(model),
               LMSUGGEST_LLAMA_SERVER=str(server), LMSUGGEST_LOOKAHEAD='1',
               LMSUGGEST_NO_PTY='1', LMSUGGEST_STATS='1', HISTORY_IGNORE='private*')
    shell = Shell(env, root)
    other = Shell(dict(env, LMSUGGEST_LOOKAHEAD='0'), root)
    try:
        cli(env, 'check-llm')
        with socket.socket(socket.AF_UNIX) as evaluation:
            evaluation.settimeout(2)
            evaluation.connect(str(root/'idle-state/daemon.sock'))
            evaluation.sendall(b'eval-model\t["slow evaluation",""]\n')
            limit = time.monotonic() + 2
            while not (root/'calls').exists():
                assert time.monotonic() < limit
                time.sleep(.002)
            other.type(b'pending-miss')
            other.wait_for(b'pending-miss')
            elapsed = urgent_request(shell)
            reply = evaluation.makefile('rb').readline()
            assert b'null' in reply and b'interrupted' in reply, reply
            assert (root/'calls').read_text().splitlines() == ['eval', 'interactive']
            assert elapsed < 140, elapsed
            print(f'PTY priority: explicit wait {elapsed:.2f} ms, calls=2 cancelled=1')
            other.type(b'\x15')
        if '--latency' in sys.argv:
            shell.run('\x15echo swift-response')
            def fast():
                shell.type(b'\x15echo swift')
                shell.wait_for(b'response')
                start = time.monotonic()
                shell.type(b'-')
                shell.wait_for(b'-')
                echo = (time.monotonic() - start) * 1000
                shell.wait_for(b'response')
                return echo, (time.monotonic() - start) * 1000
            baseline = [fast()[0] for _ in range(20)]
            with socket.socket(socket.AF_UNIX) as slow:
                slow.connect(str(root/'idle-state/daemon.sock'))
                slow.sendall(b'eval-model\t["slow evaluation",""]\n')
                limit = time.monotonic() + 2
                while (root/'calls').read_text().count('eval') < 2:
                    assert time.monotonic() < limit
                    time.sleep(.002)
                samples = [fast() for _ in range(20)]
                assert not select.select([slow], [], [], 0)[0]
                added = sorted(s[0] - b for s, b in zip(samples, baseline))[18]
                shown = sorted(s[1] for s in samples)[18]
                print(f'PTY during evaluation p95: added={added:.2f} ms display={shown:.2f} ms')
                assert added < 5 and shown <= 30
                assert b'true' in slow.recv(1024)
        shell.run('\x15true')
        inspect(shell, b'buffer=<> ghost=<>')
        cli(env, 'check-llm')
        other.type(b'echo prep')
        other.wait_for(b'echo prep')
        inspect(other, b'ghost=<>')
        shell.type(b'echo prep')
        shell.wait_for(b'ared')
        shell.type(b'\x18\x05')
        shell.wait_for(b'local model lookahead')
        shell.type(b'x')
        shell.wait_for(b'x')
        inspect(shell, b'ghost=<>')
        shell.run('\x15lmsuggest-pause')
        shell.run('true')
        shell.run('lmsuggest-resume')
        shell.type(b'echo prep')
        shell.wait_for(b'echo prep')
        inspect(shell, b'ghost=<>')
        shell.run("\x15alias remotecheck='ssh'")
        shell.run('remotecheck user@staging')
        inspect(shell, b'ghost=<>')
        cli(env, 'check-llm')
        shell.type(b'echo prep')
        shell.wait_for(b'echo prep')
        inspect(shell, b'ghost=<>')
        shell.run('\x15true')
        inspect(shell, b'ghost=<>')
        cli(env, 'check-llm')
        cli(env, 'clear')
        shell.type(b'echo prep')
        shell.wait_for(b'echo prep')
        inspect(shell, b'ghost=<>')
        shell.run('\x15echo fast-path')
        shell.run('print slow-check')
        shell.type(b'echo fast-')
        shell.wait_for(b'path')
        subprocess.run([BIN, 'adapter', 'disable'], env=env, check=True)
        cli(env, 'check-llm')
        inspect(shell, b'ghost=<path>')
        shell.run('\x15true')
        inspect(shell, b'ghost=<>')
        cli(env, 'check-llm')
        shell.type(b'echo prep')
        shell.wait_for(b'ared')
        shell.run('\x1b[C')
        assert b'lookahead' in cli(env, 'stats').stdout
        reasons = subprocess.check_output([BIN, 'stats', '--lookahead'], env=env)
        assert b'echo' not in reasons and int(dict(field.split(b'=') for field in reasons.split())[b'reused']) >= 1, reasons
        assert b'\tlookahead\t' in subprocess.check_output([BIN, 'stats', '--periods'], env=env)
        configs = subprocess.check_output([BIN, 'stats', '--config'], env=env)
        assert re.search(rb'terllm-[0-9a-f]{16}\tdisabled\tdisabled\tlookahead\t', configs), configs
        assert str(model).encode() not in configs and b'prepared' not in configs
        history = root/'idle-history'
        history.write_text('true\necho prepared\n')
        report = subprocess.check_output([BIN, 'eval', history, '--llm', '--lookahead-ms', '600000',
                                          '--next-ms', '150'], env=env, timeout=5)
        assert b'reused=1 timely_gained=1' in report, report
        rejected = subprocess.run([BIN, 'eval', '--selection-study', 'dev', '750'], env=env, capture_output=True)
        assert rejected.returncode and b'terllm' in rejected.stderr, rejected
        report = subprocess.check_output([BIN, 'eval', '--challenge', 'dev', '--llm'], env=env)
        assert b'case=runner fast=correct eligible=false calls=0' in report, report
        assert b'case=queue fast=suppressed eligible=false calls=0' in report, report
        current = next(row for row in report.splitlines() if row.startswith(b'all\tpersonal+llm\t'))
        assert current.split(b'\t')[9] == b'0', report
        if '--latency' in sys.argv:
            def key_latency(s):
                s.run('\x15print slow-check')
                inspect(s, b'buffer=<>')
                started = time.monotonic()
                s.type(b'z')
                s.wait_for(b'z')
                return (time.monotonic() - started) * 1000
            differences = [key_latency(shell) - key_latency(other) for _ in range(20)]
            print(f'PTY key echo, lookahead on minus off (20 pairs): '
                  f'median {statistics.median(differences):.2f} ms, p95 {sorted(differences)[18]:.2f} ms')
    finally:
        other.close()
        shell.close()
        cli(env, 'stop')


    check_inference_stop(env, root)
    model = root/'chat.gguf'
    model.touch()
    env.update(LMSUGGEST_MODEL=str(model), LMSUGGEST_SELECT='1', LMSUGGEST_LOOKAHEAD='0',
               LMSUGGEST_HOME=str(root/'select-state'))
    shell = Shell(env, root)
    try:
        for line in ['print second word', 'print first word', 'print first word']:
            shell.run(line)
        shell.type(b'print')
        shell.wait_for(b'first word')
        cli(env, 'check-llm')
        shell.type(b' ')
        shell.wait_for(b'second word')
        shell.type(b'\x18\x05')
        shell.wait_for(b'model selection')
        shell.type(b'\x1b[C')
        shell.wait_for(b'second word')
        inspect(shell, b'buffer=<print second word>')
        shell.type(b'\x15print')
        shell.wait_for(b'first word')
        cli(env, 'check-llm')
        shell.type(b' ')
        shell.wait_for(b'second word')
        shell.type(b'\x1b[1;5C')
        inspect(shell, b'buffer=<print second>')
        shell.type(b'\x15print')
        shell.wait_for(b'first word')
        cli(env, 'check-llm')
        shell.type(b' ')
        shell.wait_for(b'second word')
        shell.type(b'\x1b')
        shell.wait_for(b'\x1b[11D')
        inspect(shell, b'ghost=<>')
        shell.run('\x15unset LMSUGGEST_SELECT')
        shell.type(b'print ')
        shell.wait_for(b'first word')
    finally:
        shell.close()
        cli(env, 'stop')


    rules_env = dict(env, LMSUGGEST_WORK='rules', LMSUGGEST_SELECT='0',
                     LMSUGGEST_HOME=str(root/'rules-state'))
    shell = Shell(rules_env, root)
    try:
        shell.run('function ssh { return 0; }')
        shell.run('alias remote=ssh')
        for name in ['left', 'right']:
            shell.run('remote '+name+'.c')
            shell.run('print '+name+'.o')
            shell.run('true '+name+'.c')
            shell.run('remote '+name+'.o')
            cli(rules_env, 'check-llm')
        assert b'<name>' not in shell.run('lmsuggest patterns')
        cli(rules_env, 'clear')
        for name in ['alpha', 'beta']:
            shell.run('true '+name+'.c')
            shell.run('print '+name+'.o')
            cli(rules_env, 'check-llm')
        shell.run('true gamma.c')
        shell.type(b'print ')
        shell.wait_for(b'gamma.o')
        shell.type(b'\x18\x05')
        shell.wait_for(b'validated filename')
        assert b'active' in shell.run('\x15lmsuggest patterns')
        shell.run('lmsuggest learn patterns on')
        assert b'<name>' not in shell.run('lmsuggest patterns')
        for name in ['one', 'two']:
            shell.run('true '+name+'.c')
            shell.run('print '+name+'.o')
            cli(rules_env, 'check-llm')
        shell.close()
        cli(rules_env, 'stop')
        shell = Shell(rules_env, root)
        assert b'saved\tfilename' in shell.run('lmsuggest patterns')
        shell.run('true three.c')
        shell.type(b'print thr')
        shell.wait_for(b'ee.o')
        shell.type(b'\x18\x05')
        shell.wait_for(b'saved validated filename')
        shell.run('\x15print different.o')
        assert b'<name>' not in shell.run('lmsuggest patterns')
        shell.run('lmsuggest learn patterns off')
        shell.run('lmsuggest forget-patterns')
        assert b'<name>' not in shell.run('lmsuggest patterns')
        for name in ['login', 'billing']:
            shell.run('true src/'+name+'.py')
            shell.run('print tests/test_'+name+'__unit.py')
            cli(rules_env, 'check-llm')
        shell.run('true src/search.py')
        shell.type(b'print tests/test_s')
        shell.wait_for(b'earch__unit.py')
        assert b'tests/test_' in shell.run('\x15lmsuggest patterns')
        shell.run('lmsuggest forget-patterns')
        report = subprocess.check_output([BIN, 'eval', '--synthetic', '--work', 'rules', '--llm'],
                                         env=rules_env, timeout=10)
        assert b'gained=2 ' in report, report
        report = subprocess.check_output([BIN, 'eval', '--synthetic', '--work', 'structure', '--llm', '--select'],
                                         env=rules_env, timeout=10)
        modes = {row[1]: row for row in (line.split(b'\t') for line in report.splitlines()) if row[0] == b'all'}
        combined = modes[b'work+select+llm']
        assert combined[2] == modes[b'personal'][2] and int(combined[9]) > int(modes[b'personal+llm'][9]) > 0, report
        def policies(report):
            return {line.split()[0]: dict(item.split(b'=') for item in line.split()[1:])
                    for line in report.splitlines() if line.startswith(b'policy:')}

        def paired(idle, lead, budget='500'):
            return policies(subprocess.check_output([BIN, 'eval', '--combined', idle, lead, '--next-ms', budget], env=rules_env, timeout=10))
        results = paired('10000', '10000')
        both = results[b'policy:both']
        assert len(results) == 5 and int(both[b'reused']) and int(both[b'selected']), results
        assert int(both[b'top1']) > int(results[b'policy:conditional'][b'top1']), results
        late = paired('0', '150')[b'policy:both']
        assert late[b'reused'] == late[b'selected'] == b'0', late
        assert late[b'cancelled'] == late[b'idle_calls'] and late[b'select_calls'] == b'0', late
        for mode in paired('10000', '10000', '0').values():
            assert mode[b'shown'] == mode[b'top1'] == mode[b'net_keys'] == b'0', mode
        def lookahead(idle, budget='150'):
            report = subprocess.check_output([BIN, 'eval', '--lookahead-study', idle, '--next-ms', budget],
                                             env=rules_env, timeout=10)
            assert b'paired-alpha' not in report and b'echo prepared' not in report, report
            return policies(report)
        expired = lookahead('10000', '0')[b'policy:current']
        assert expired[b'late'] == expired[b'top1'] == b'0' and int(expired[b'rank_late']) > 0, expired
        study = lookahead('10000')
        for mode in (b'policy:current', b'policy:focused'):
            row = study[mode]
            assert int(row[b'timely_gained']) == int(row[b'reused']) == 1, row
            reasons = [int(row[key]) for key in b'ineligible cancelled late mismatch fast reused'.split()]
            assert reasons[2] == 0 and all(reasons[:2] + reasons[3:]) and sum(reasons) == int(row[b'n']), row
        assert lookahead('0')[b'policy:focused'][b'reused'] == b'0'
        for split in ('dev', 'test'):
            report = subprocess.check_output([BIN, 'eval', '--selection-study', split, '10000'], env=rules_env, timeout=10)
            comparisons = policies(report)
            for mode in (b'policy:current', b'policy:evidence'):
                values = comparisons[mode]
                assert values[b'gained'] == values[b'lost'] == values[b'invalid'] == b'1', values
                assert values[b'changed'] == values[b'correct_abstain'] == b'2', values
                assert values[b'calls'] == b'5' and values[b'wrong'] == b'1', values
            assert report.count(b'correct_abstain=2') == 2 and report.count(b'case=tie result=hidden') == 3, report
        delayed = policies(subprocess.check_output([BIN, 'eval', '--selection-study', 'dev', '160'], env=rules_env, timeout=10))
        for mode in (b'policy:current', b'policy:evidence'):
            assert delayed[mode][b'late'] == b'5' and delayed[mode][b'changed'] == b'0', delayed
            assert delayed[mode][b'net_keys'] == delayed[b'policy:fast'][b'net_keys'], delayed
        corpus = subprocess.check_output([BIN, 'eval', '--corpus', '--llm'], env=rules_env, timeout=5)
        assert any(b'llm task=select n=2' in line and b'invalid=1' in line for line in corpus.splitlines()), corpus
        assert b'llm task=abstain n=2' in corpus, corpus
        rejected = root/'unverified.json'
        result = subprocess.run([BIN, 'eval', '--corpus', '--distill', rejected, '--licensed-teacher'],
                                env=rules_env, capture_output=True, timeout=5)
        assert result.returncode and b'insufficient verified' in result.stderr and not rejected.exists(), result
        assert b'teacher=licensed-local-ChatML split=train task=abstain verified=0 rejected=3' in result.stdout, result.stdout
        assert b'fast task=complete' in result.stdout
        for action in ['forget-patterns', 'clear']:
            shell.run('true slow.c')
            shell.run('print slow.o')
            inspect(shell, b'buffer=<>')
            subprocess.run([BIN, action], env=rules_env, cwd=root, check=True)
            cli(rules_env, 'check-llm')
            assert b'<name>' not in shell.run('lmsuggest patterns')
        shell.close()
        cli(rules_env, 'stop')
        shell = Shell(rules_env, root)
        assert b'<name>' not in shell.run('lmsuggest patterns')
    finally:
        shell.close()
        cli(rules_env, 'stop')

    args = [BIN, 'eval', '--synthetic', '--select']
    fallback = subprocess.run(args, env=rules_env, capture_output=True, check=True, timeout=5)
    assert b'Selection unavailable' in fallback.stderr and b'all\tselect\t' in fallback.stdout, fallback
    combined = subprocess.run([*args, '--llm'], env=rules_env, capture_output=True, timeout=5)
    assert combined.returncode and b'requires a running daemon' in combined.stderr, combined
    assert b'select+llm' not in combined.stdout, combined
    model.unlink()
    env.update(LMSUGGEST_HOME=str(root/'no-model-state'))
    shell = Shell(env, root)
    try:
        shell.run('print first word')
        shell.type(b'print ')
        shell.wait_for(b'first word')
    finally:
        shell.close()
        cli(env, 'stop')


def can_activate(run, report, version):
    assert b'pty_n=10' in report and b'hardware=' in report, report
    values = {k: int(v) for k, v in re.findall(rb'(\w+_us)=(\d+)', report)}
    assert values[b'cold_us'] > 0 and values[b'warm_p95_us'] > 0, report
    if b'eligible=true not applied' in report:
        return True
    # A slow runner must reject activation. Only the dedicated latency run
    # requires the host to meet the performance targets.
    assert '--latency' not in sys.argv, report
    assert values[b'added_echo_p95_us'] >= 5000 or values[b'ghost_p95_us'] > 30000, report
    run('adapter', 'use', version, ok=False)
    print('Activation correctly rejected on slow host:', report)
    return False


def check_forget_reply(env, root):
    with tempfile.TemporaryDirectory(dir=root) as state, socket.socket(socket.AF_UNIX) as listener:
        listener.bind(state + '/daemon.sock')
        listener.listen()
        listener.settimeout(3)
        for cmd, reply, expected in [
            ('patterns', b'', b''), ('forget-patterns', b'ok\n', b'ok\n'),
            ('forget-patterns', b'', b'no response'), ('forget-patterns', b'o', b'invalid'),
            ('forget-patterns', b'ok\nerror', b'invalid'), ('forget-patterns', None, b'timed out'),
        ]:
            with subprocess.Popen([BIN, cmd], env=dict(env, LMSUGGEST_HOME=state),
                                  stdout=subprocess.PIPE, stderr=subprocess.PIPE) as proc:
                with listener.accept()[0] as conn:
                    conn.settimeout(3)
                    with conn.makefile('rb') as request:
                        assert request.readline().startswith(cmd.encode() + b'\t')
                    if reply is not None:
                        conn.sendall(reply)
                        conn.shutdown(socket.SHUT_WR)
                    out, err = proc.communicate(timeout=6)
                if cmd == 'patterns' or reply == b'ok\n':
                    assert proc.returncode == 0 and out == expected, (out, err)
                else:
                    assert proc.returncode != 0 and not out and expected in err, (out, err)


def check_clear_during_execution(env, root):
    env = dict(env, LMSUGGEST_HOME=str(root/'clear-running'), LMSUGGEST_NO_PTY='1')
    first, second = Shell(env, root), Shell(env, root)
    try:
        for keys in (b'\x1b[C', b'\x1b[1;5C', b'\x18\x0e'):
            first.run('echo preexisting argument')
            first.type(b'echo pre')
            first.wait_for(b'existing argument')
            if keys == b'\x18\x0e':
                second.run('lmsuggest forget-patterns')
            second.run('lmsuggest clear')
            inspect(first, b'buffer=<echo pre> ghost=<>')
            first.type(keys + b'\x18\x02')
            first.wait_for(b'buffer=<echo pre> ghost=<>')
            first.run('\x15')
        first.run('function hold { [[ $1 == after-clear ]] && return 0; print waiting; read -r answer; }')
        first.type(b'hold before-clear\r')
        first.wait_for(b'waiting')
        second.run('lmsuggest clear')
        first.run('continue')
        with sqlite3.connect(root/'clear-running/history.sqlite3') as db:
            assert not db.execute("SELECT line FROM history WHERE line LIKE 'hold %'").fetchall()
        with socket.socket(socket.AF_UNIX) as delayed:
            delayed.settimeout(2)
            delayed.connect(str(root/'clear-running/daemon.sock'))
            replies = delayed.makefile('rb')
            delayed.sendall(b'protocol\n')
            greeting = replies.readline()
            delayed.sendall(greeting.rstrip() + b'\tdelayed\t\t\t\n')
            for seq in (b'1', b'2'):
                first.run('echo delayed-rejection')
                delayed.sendall(b'track\tdelayed\tcontrol\npredict\tdelayed\t' + seq + b'\t/\techo delayed-\n')
                assert b'echo delayed-rejection' in replies.readline()
                delayed.sendall(b'shown\tdelayed\tunused/project\t123\nprotocol\n')
                assert replies.readline() == greeting
                if seq == b'1':
                    cli(env, 'clear')
                    assert replies.readline() == b'reset\n'
                delayed.sendall(b'action\tdelayed\t0\treject\t0\nfeedback\tdelayed\t' + seq +
                                b'\treject\techo delayed-rejection\nabandon\tdelayed\nprotocol\n')
                assert replies.readline() == greeting
                with sqlite3.connect(root/'clear-running/history.sqlite3') as db:
                    expected = [] if seq == b'1' else [(-1,)]
                    assert db.execute('SELECT weight FROM feedback').fetchall() == expected
            replies.close()
        first.run('hold after-clear')
    finally:
        first.close()
        second.close()
        cli(env, 'stop')
    with sqlite3.connect(root/'clear-running'/'history.sqlite3') as db:
        assert db.execute("SELECT line FROM history WHERE line LIKE 'hold %'").fetchall() == [('hold after-clear',)]
    shell = Shell(env, root)
    try:
        with sqlite3.connect(root/'clear-running/history.sqlite3') as db:
            assert db.execute('SELECT weight FROM feedback').fetchall() == [(-1,)]
            assert db.execute('SELECT sum(rejected) FROM usage').fetchone() == (1,)
        shell.type(b'hold ')
        shell.wait_for(b'after-clear')
        inspect(shell, b'ghost=<after-clear>')
    finally:
        shell.close()
        cli(env, 'stop')


def check_preferences(env, root):
    env = dict(env, LMSUGGEST_HOME=str(root/'prefs'), LMSUGGEST_NO_PTY='1',
               LMSUGGEST_STATS='0', HISTORY_IGNORE='private*')
    def run(*args, ok=True):
        p = subprocess.run([BIN, *args], env=env, timeout=5, capture_output=True)
        assert (p.returncode == 0) == ok, p
        return p.stdout + p.stderr
    shell = Shell(env, root)
    try:
        for line in ['print lighter'] + ['print light'] * 7 + ['pwd']:
            shell.run(line)
        assert b'no consent' in run('eval', '--preferences', ok=False)
        run('learn', 'preferences', 'on')
        for line in ['true ~/.ssh/config', 'true safe', 'true safe', 'pwd']:
            shell.run(line)
        shell.type(b'true ')
        shell.wait_for(b'safe')
        shell.type(b'\x18\x0e\x1b[C\x15true safe')
        shell.run('')
        shell.type(b'print ')
        shell.wait_for(b'light')
        shell.type(b'\x18\x0e')
        shell.wait_for(b'er')
        shell.type(b'\x1b[C')
        shell.wait_for(b'er')
        shell.type(b'\x03')
        shell.wait_for(b'AS> ')
        shell.type(b'print lighte')
        shell.wait_for(b'lighter')
        shell.run('\x1b[C')
        assert b'pairs=0' in run('eval', '--preferences')
        shell.type(b'print ')
        shell.wait_for(b'light')
        shell.run('\x1b[Cer')
        report = run('eval', '--preferences')
        assert b'selections=0 corrections=1' in report, report
        shell.type(b'print ')
        shell.wait_for(b'light')
        shell.type(b'\x18\x0e')
        shell.wait_for(b'er')
        shell.run('\x1b[C')
        assert b'selections=1 corrections=1' in run('eval', '--preferences')
        shell.type(b'print ')
        shell.wait_for(b'light')
        shell.type(b'\x1b')
        shell.wait_for(b'\x08')
        shell.type(b'\x18\x02')
        shell.wait_for(b'ghost=<>')
        shell.run('\x15print ignored')
        shell.run('print long argument')
        shell.type(b'print lon')
        shell.wait_for(b'g argument')
        shell.run('\x1b[1;5C continued')
        shell.run('lmsuggest-pause')
        shell.run('print paused')
        shell.run('lmsuggest-resume')
        assert b'insufficient preferences: 2/10' in run('eval', '--preferences')
        shell.close()
        run('stop')
        shell = Shell(env, root)
        assert b'pairs=2' in run('eval', '--preferences')
        for line in ['echo brighter', 'echo bright', 'echo bright', 'echo bright', 'pwd']:
            shell.run(line)
        for _ in range(8):
            shell.type(b'echo ')
            shell.wait_for(b'bright')
            shell.run('\x1b[Cer')
        report = run('eval', '--preferences')
        assert b'pairs=10' in report and b'test=[improved' in report, report
        report = run('eval', '--dpo')
        assert b'eligible=false' in report and b'vs-light' in report, report
        run('adapter', 'use', '1', ok=False)
        run('learn', 'preferences', 'off')
        run('learn', 'preferences', 'on')
        assert b'pairs=0' in run('eval', '--preferences')
        run('clear')
        assert b'no consent' in run('eval', '--preferences', ok=False)
        assert b'no consent' in run('eval', '--dpo', ok=False)
        run('learn', 'preferences', 'on')
        assert b'insufficient preferences' in run('eval', '--dpo')
        for tool, count in [('print', 6), ('echo', 2), ('true', 2)]:
            for arg in ['lighter', 'light', 'light', 'light']:
                shell.run(f'{tool} {arg}')
            shell.run('pwd')
            for _ in range(count):
                shell.type(f'{tool} '.encode())
                shell.wait_for(b'light')
                shell.run('\x1b[Cer')
        report = run('eval', '--dpo')
        assert b'vs-light validation=[improved' in report, report
        assert b'base_keys=8 net_keys=12 gained=2 lost=0' in report, report
        version = re.search(rb'dpo version=(\d+)', report)[1].decode()
        if not can_activate(run, report, version):
            return
        run('adapter', 'use', version)
        shell.close()
        run('stop')
        model = root/'combined-chat.gguf'
        model.touch()
        env.update(LMSUGGEST_MODEL=str(model), LMSUGGEST_LLAMA_SERVER=str(selection_server(root)),
                   LMSUGGEST_SELECT='1')
        shell = Shell(env, root)
        shell.type(b'echo ')
        shell.wait_for(b'lighter')
        shell.type(b'\x18\x05')
        shell.wait_for(b'dpo v'+version.encode())
        # DPO promotes lighter; the selector's second choice is now light.
        for _ in range(10):
            # zle -M redraws the previous suffix after its message. Drain that
            # redraw before matching "light", which also occurs in "lighter".
            shell.type(b'\x15')
            inspect(shell, b'buffer=<> ghost=<>')
            shell.type(b'echo')
            shell.wait_for(b'light')
            cli(env, 'check-llm')
            shell.type(b' ')
            shell.wait_for(b'light')
            shell.type(b'\x18\x05')
            shell.wait_for(b'model selection')
            inspect(shell, b'buffer=<echo > ghost=<light>')
        print(f'{os.uname().machine} DPO + model selection: 10 trials, 0 failures')
        shell.type(b'\x15')
        inspect(shell, b'buffer=<> ghost=<>')
        run('adapter', 'disable')
        shell.type(b'echo ')
        shell.wait_for(b'light')
        shell.type(b'\x18\x02')
        shell.wait_for(b'ghost=<light>')
        run('adapter', 'rollback')
        shell.type(b'\x15echo ')
        shell.wait_for(b'lighter')
        run('clear')
        shell.close()
        run('stop')
        shell = Shell(env, root)
        assert b'active=0 previous=0' in run('adapter', 'list')
        run('adapter', 'use', version, ok=False)
        shell.run('print ordinary')
        shell.type(b'print ord')
        shell.wait_for(b'inary')
    finally:
        shell.close()
        cli(env, 'stop')


def adapter_trace():
    # Distinct predecessors keep these held-out rankings eligible for a reorder.
    train = ['print legacy'] * 7 + ['true']
    for n in range(5):
        train.extend([f'true {n} start', 'print recent'])
    for name in ('a', 'b'):
        train.extend([f'true {name} start', 'print recent'] + ['pwd'] * 4)
    return train


def check_adapter(env, root):
    env = dict(env, LMSUGGEST_HOME=str(root/'personal'), LMSUGGEST_NO_PTY='1',
               LMSUGGEST_STATS='0', HISTORY_IGNORE='print private*')
    def run(*args, ok=True):
        p = subprocess.run([BIN, *args], env=env, timeout=5, capture_output=True)
        assert (p.returncode == 0) == ok, p
        return p.stdout + p.stderr
    shell = Shell(env, root)
    try:
        shell.run('print earlier')
        shell.run('function ssh { return 0; }')
        assert b'no consent' in run('eval', '--lora', ok=False)
        run('learn', 'lora', 'on')
        assert str(root/'.ssh/config').encode() in shell.run('print ~/.ssh/config')
        for line in ['false', 'print private-data', ' print hidden', "print '~/.ssh/config'", r'\ssh user@staging', "'ssh' user@staging", 'lmsuggest-pause',
                     'print paused', 'lmsuggest-resume']:
            shell.run(line)
        assert b'0/10' in run('eval', '--lora')
        run('clear')
        run('learn', 'lora', 'on')
        # Repeated transitions are already preferred by the fast ranker.
        for line in ['print legacy'] * 7 + ['print recent'] * 13:
            shell.run(line)
        assert b'insufficient comparable examples' in run('eval', '--lora')
        run('clear')
        run('learn', 'lora', 'on')
        for line in adapter_trace():
            shell.run(line)
        shell.type(b'print rec')
        shell.wait_for(b'ent')
        shell.run('\x1b[C')
        shell.type(b'print rec')
        shell.wait_for(b'ent')
        shell.run('\x1b[C-edited')
        assert b'incompatible' in run('eval', '--lora', 'other', ok=False)
        report = run('eval', '--lora')
        assert b'events=30' in report and b'test=[improved' in report, report
        if not can_activate(run, report, '1'):
            return
        for _ in range(2):
            shell.type(b'print leg')
            shell.wait_for(b'acy')
            shell.run('\x1b[C')
        assert b'active=0' in run('adapter', 'list')
        run('adapter', 'use', '1')
        run('adapter', 'use', '999', ok=False)
        assert b'active=1' in run('adapter', 'list')
        assert b'pty_n=10' in run('adapter', 'list')
        shell.close()
        assert b'legacy displays without configuration: 0' in run('stats', '--config')
        assert len(run('stats', '--config').splitlines()) == 2
        assert len(run('stats', '--config', '--periods').splitlines()) == 2
        cli(env, 'stop')
        shell = Shell(dict(env, LMSUGGEST_STATS='1', LMSUGGEST_WORK='structure'), root)
        shell.type(b'print ')
        shell.wait_for(b'recent')
        shell.type(b'\x18\x05')
        shell.wait_for(b'lora v1')
        run('adapter', 'disable')
        shell.type(b'\x1b[C')
        shell.wait_for(b'recent')
        assert b'AS> ' not in shell.screen
        shell.type(b'\x15print ')
        shell.wait_for(b'legacy')
        assert b'active=1' in run('adapter', 'rollback')
        shell.type(b'\x15print ')
        shell.wait_for(b'recent')
        run('adapter', 'disable')
        shell.run('\x15true')
        configs = run('stats', '--config')
        assert b'disabled\tlora-v1\tstructure\tcontrol\t' in configs, configs
        assert b'disabled\tdisabled\tstructure\tcontrol\t' in configs, configs
        daily = run('stats', '--periods', '--config')
        assert b'disabled\tlora-v1\tstructure\tcontrol\t' in daily and b'disabled\tdisabled\tstructure\tcontrol\t' in daily
        run('clear')
        shell.close()
        cli(env, 'stop')
        shell = Shell(env, root)
        assert b'active=0 previous=0' in run('adapter', 'list')
        run('adapter', 'use', '1', ok=False)
        run('learn', 'lora', 'off')
        assert b'no consent' in run('eval', '--lora', ok=False)
    finally:
        shell.close()
        cli(env, 'stop')


def check_work(env, root):
    student = root/'student.json'
    for mode in ['--distill', '--student']:
        report = subprocess.check_output([BIN, 'eval', '--corpus', mode, student], env=env, timeout=5)
        for task in [b'complete', b'select', b'abstain']:
            assert b'copy-int8 task='+task+b' n=2 correct=2' in report, report
    assert student.stat().st_mode & 0o777 == 0o600
    fifo = root/'student.pipe'
    os.mkfifo(fifo)
    assert b'fast task=select' in subprocess.run([BIN, 'eval', '--corpus', '--student', fifo],
                                               env=env, capture_output=True, check=True, timeout=5).stdout
    student.write_text('[]')
    result = subprocess.run([BIN, 'eval', '--corpus', '--student', student], env=env,
                            check=True, capture_output=True, timeout=5)
    assert b'Student unavailable' in result.stderr and b'fast task=select' in result.stdout
    vectors = root/'operations.vec'
    vectors.write_text('verify 1 0\ncheck 0.99 0.01\ninspect 0 1\nexamine 0.01 1\npublish -1 0\nswitch 0 1\n')
    report = subprocess.check_output([BIN, 'eval', '--synthetic', '--work', 'compare'],
                                     env=dict(env, LMSUGGEST_VECTORS=str(vectors)))
    rows = {row.split()[1]: dict(field.split('=') for field in row.split()[2:])
            for row in report.decode().splitlines() if row.startswith('Retrieval ')}
    assert set(rows) == {'structure', 'embedding', 'sequence', 'both'}, report
    assert len({row['cases'] for row in rows.values()}) == 1, report
    for name, gained in [('structure', 0), ('embedding', 1), ('sequence', 1), ('both', 2)]:
        row = rows[name]
        assert int(row['gained']) == gained and row['lost'] == '0', report
        assert row['wrong'] == rows['structure']['wrong'], report
        assert int(row['index_bytes']) > 0 and int(row['search_ns']) > 0, report
    for mode in ['structure', 'embedding', 'sequence', 'both']:
        output = subprocess.check_output([BIN, 'eval', '--synthetic', '--work', mode],
                                         env=dict(env, LMSUGGEST_VECTORS=str(vectors)))
        assert b'Work '+mode.encode()+b' vs personal:' in output, output
        gains = 5 if mode in ('sequence', 'both') else 4
        assert re.search(rb'vs single-step: .*gained=%d lost=0 wrong=.*saved_keys=.*us=' % gains, output), output
        if mode == 'embedding':
            assert b'embedding_used=3' in output, output
    output = subprocess.check_output([BIN, 'eval', '--synthetic', '--work', 'task'], env=env)
    assert re.search(rb'vs fixed-task: .*gained=1 lost=0 wrong=.*saved_keys=.*us=', output), output
    pipe = root/'vectors-fifo'
    os.mkfifo(pipe)
    report = subprocess.check_output([BIN, 'eval', '--synthetic', '--work', 'embedding'],
                                     env=dict(env, LMSUGGEST_VECTORS=str(pipe)), timeout=5)
    assert re.search(rb'structure_only=[1-9]\d* embedding_used=0', report)
    for available in (True, False):
        settings = dict(env, LMSUGGEST_WORK='sequence', LMSUGGEST_STATS='1', LMSUGGEST_NO_PTY='1',
                        LMSUGGEST_VECTORS=str(vectors if available else pipe), LMSUGGEST_HOME=str(root/'retrieval-stats'))
        shell = Shell(settings, root)
        try:
            for name in ['blue', 'pink']:
                shell.run('true verify feature/'+name)
                shell.run('true inspect logs')
                shell.run('print rerun '+name)
            for verb, name in [('verify', 'gold'), ('check', 'green')] if available else [('verify', 'silver')]:
                shell.run(f'true {verb} feature/{name}')
                shell.run('true inspect logs')
                shell.type(b'print rerun ' + name[:2].encode())
                shell.wait_for(name[2:].encode())
                shell.run('\x1b[C')
        finally:
            shell.close()
            cli(settings, 'stop')
    by_day = subprocess.check_output([BIN, 'stats', '--config', '--periods'], env=settings)
    for method in (b'structure', b'embedding', b'fallback'):
        assert b'\tsequence:' + method + b'\tcontrol\t' in by_day, by_day
    assert b'feature/' not in by_day and b'green' not in by_day and str(root).encode() not in by_day
    # A new daemon imports HISTFILE; don't seed it with the green acceptance above.
    home = root/'work-home'
    home.mkdir()
    env = dict(env, HOME=str(home), LMSUGGEST_WORK='both', LMSUGGEST_VECTORS=str(vectors),
               LMSUGGEST_NO_PTY='1', LMSUGGEST_HOME=str(root/'work-state'))
    shell = Shell(env, root)
    try:
        for name in ['blue', 'pink']:
            shell.run('true verify feature/'+name)
            shell.run('true inspect logs')
            shell.run('print rerun '+name)
        shell.run('true check feature/green')
        shell.run('true examine logs')
        shell.type(b'print rerun gr')
        shell.wait_for(b'een')
        shell.type(b'\x18\x05')
        shell.wait_for(b'sequence embedding')
        shell.run('\x15true check feature/gold')
        shell.run('true examine deployment')
        shell.type(b'print rerun go')
        shell.wait_for(b'rerun go')
        inspect(shell, b'ghost=<>')
        shell.run('\x15lmsuggest-pause')
        shell.run('lmsuggest-resume')
        shell.run('true check feature/green')
        shell.run('true examine logs')
        shell.type(b'print rerun gr')
        shell.wait_for(b'rerun gr')
        inspect(shell, b'buffer=<print rerun gr> ghost=<>')
        # An empty screen alone can precede the daemon's decision.
        why = shell.run('\x15lmsuggest why')
        assert b'No eligible candidates.' in why, why
        for kind, suite in [('debug', 'quick'), ('release', 'full')]:
            for name in ['leo', 'virgo']:
                shell.run(f'true mode {kind}')
                shell.run(f'true build feature/{name}')
                shell.run('true inspect')
                shell.run(f'print {suite} {name}')
        for kind, suite in [('debug', 'quick'), ('release', 'full')]:
            shell.run(f'true mode {kind}')
            shell.run('true build feature/orion')
            shell.run('true inspect')
            shell.type(b'print ')
            shell.wait_for(f'{suite} orion'.encode())
            shell.type(b'\x18\x05')
            shell.wait_for(b'similar work')
            shell.wait_for(b'this session')
            shell.wait_for(b'2 commands ago')
            shell.type(b'\x15')
        assert b'saved\t' not in shell.run('lmsuggest patterns')
        shell.run('lmsuggest learn patterns on')
        other = root/'other-project'
        other.mkdir()
        for action in ['forget-patterns', 'learn patterns off', 'clear']:
            for name in ['401', '502']:
                shell.run('true compile '+name)
                shell.run('true inspect')
                shell.run('print retry '+name)
            assert b'saved\tsequence' in shell.run('lmsuggest patterns')
            shell.close()
            cli(env, 'stop')
            shell = Shell(env, other)
            shell.run('true compile 603')
            shell.run('true inspect')
            shell.type(b'print retry 60')
            shell.wait_for(b'retry 60')
            inspect(shell, b'ghost=<>')
            shell.run('\x15lmsuggest forget-patterns')
            shell.close()
            shell = Shell(env, root)
            shell.run('true inspect')
            shell.type(b'print retry 60')
            shell.wait_for(b'retry 60')
            inspect(shell, b'ghost=<>')
            shell.run('\x15true compile 603')
            shell.run('true inspect')
            shell.type(b'print retry 60')
            shell.wait_for(b'3')
            inspect(shell, b'ghost=<3>')
            shell.type(b'\x18\x05')
            shell.wait_for(b'saved sequence')
            shell.run('\x15lmsuggest '+action)
            shell.close()
            cli(env, 'stop')
            shell = Shell(env, root)
            shell.run('lmsuggest learn patterns on')
            assert b'saved\t' not in shell.run('lmsuggest patterns')
            shell.run('true compile 704')
            shell.run('true inspect')
            shell.type(b'print retry 70')
            shell.wait_for(b'retry 70')
            inspect(shell, b'ghost=<>')
            shell.type(b'\x15')
        cli(env, 'clear')
        shell.run('function ssh { return 0; }')
        shell.run('alias remote=ssh')
        for name in ['alpha', 'beta']:
            shell.run('remote verify feature/'+name)
            shell.run('print diagnose '+name)
            shell.run('true verify feature/'+name)
            shell.run('remote diagnose '+name)
        shell.run('unalias remote')
        shell.run('function remote { return 0; }')
        for source, target in [('remote', 'print'), ('true', 'remote')]:
            shell.run(source+' verify feature/gamma')
            shell.type((target+' diagnose ga').encode())
            shell.wait_for(b'diagnose ga')
            inspect(shell, b'ghost=<>')
            shell.type(b'\x15')
        cli(env, 'clear')
        for name in ['alpha', 'beta']:
            shell.run('false verify feature/'+name)
            shell.run('print diagnose '+name)
        shell.run('false check feature/gamma')
        shell.type(b'print diagnose ')
        shell.wait_for(b'gamma')
        shell.type(b'\x18\x05')
        shell.wait_for(b'embedding')
        shell.run('\x15lmsuggest-pause')
        shell.run('lmsuggest-resume')
        shell.run('false check feature/delta')
        shell.type(b'print diagnose ')
        shell.wait_for(b'print diagnose ')
        shell.type(b'\x18\x02')
        assert b'ghost=<delta>' not in shell.wait_for(b'ghost=<')
        for name in ['one', 'two']:
            shell.run('\x15false verify feature/'+name)
            shell.run('print diagnose '+name)
        shell.run('false check feature/pending')
        shell.type(b'print diagnose ')
        cli(env, 'clear')
        shell.close()
        cli(env, 'stop')
        shell = Shell(dict(env, LMSUGGEST_WORK='off'), root)
        assert vectors.is_file()
        shell.run('false check feature/again')
        shell.type(b'print diagnose ')
        shell.wait_for(b'print diagnose ')
        shell.type(b'\x18\x02')
        shell.wait_for(b'ghost=<>')
    finally:
        shell.close()
        cli(env, 'stop')


    env.update(LMSUGGEST_WORK='sequence', LMSUGGEST_HOME=str(root/'semantic-state'))
    shell = Shell(env, root)

    def confirm_route(s):
        for name in ('oak', 'elm'):
            s.run('true verify feature/'+name)
            s.run('true inspect logs')
            s.run('print rebuild '+name)

    def lookup(s, expected):
        s.run('true check feature/maple')
        s.run('true examine logs')
        s.type(b'print rebuild ma')
        s.wait_for(b'ple' if expected else b'rebuild ma')
        inspect(s, b'ghost=<ple>' if expected else b'ghost=<>')
        s.type(b'\x15')

    try:
        shell.run('lmsuggest learn patterns on')
        confirm_route(shell)
        lookup(shell, True)
        shell.close()
        cli(env, 'stop')
        shell = Shell(env, root)
        lookup(shell, False)  # The structural template survives, its embedding does not.
        confirm_route(shell)
        lookup(shell, True)
        for name in ('one', 'two'):
            shell.run('true verify feature/'+name)
            shell.run('echo inspect')
            shell.run('print process '+name)
        shell.run('true verify feature/three')
        shell.run('echo examine')  # File/argument names are not interchangeable verbs.
        shell.type(b'print process th')
        shell.wait_for(b'process th')
        inspect(shell, b'ghost=<>')
        shell.run('\x15true check feature/maple')
        shell.run('true examine logs')
        shell.type(b'print rebuild ma')
        cli(env, 'clear')
        shell.type(b'\x15')
        lookup(shell, False)  # Restart alone would also discard the in-memory index.
        shell.close()
        cli(env, 'stop')
        shell = Shell(env, root)
        lookup(shell, False)
        assert vectors.is_file()
        shell.close()
        shell = Shell(dict(env, LMSUGGEST_WORK='off'), root)
        confirm_route(shell)
        lookup(shell, False)
    finally:
        shell.close()
        cli(env, 'stop')

    env.update(LMSUGGEST_WORK='task', LMSUGGEST_HOME=str(root/'task-state'))
    shell = Shell(env, root)
    other = Shell(env, root)
    try:
        for name in ['winter', 'spring']:
            shell.run('true compile '+name)
            shell.run('true logs')
            shell.run('pwd')
            shell.run('print retry '+name)
        shell.run('true compile summer')
        other.run('lmsuggest learn patterns on')
        other.run('lmsuggest learn patterns off')
        shell.run('true logs')
        shell.type(b'print retry ')
        shell.wait_for(b'summer')
        shell.type(b'\x18\x05')
        shell.wait_for(b'task')
        for s, cmd in [(other, 'true logs'), (shell, '\x15true switch project'), (shell, 'false')]:
            s.run(cmd)
            s.type(b'print retry su')
            s.wait_for(b'retry su')
            inspect(s, b'ghost=<>')
            s.type(b'\x15')
        shell.run('true compile autumn')
        shell.run('false')
        shell.run('true logs')
        shell.type(b'print retry au')
        shell.wait_for(b'retry au')
        inspect(shell, b'ghost=<>')
        shell.type(b'\x15')
        shell.run('function git { return 0; }')
        shell.run('git add .')
        shell.run('pwd')
        shell.type(b'git co')
        shell.wait_for(b'mmit')
        shell.type(b'\x18\x05')
        shell.wait_for(b'resume commit')
        for s, action in [(other, 'pwd'), (shell, '\x15lmsuggest-pause'),
                          (shell, 'lmsuggest-resume'), (shell, 'cd /'), (shell, 'clear'), (shell, 'exit')]:
            if action in ('cd /', 'clear', 'exit'):
                shell.run('git add -u')
                shell.run('pwd')
                shell.type(b'git co')
                shell.wait_for(b'mmit')
                shell.type(b'\x15')
                if action == 'clear':
                    cli(env, 'clear')
                    action = 'pwd'
                elif action == 'exit':
                    shell.close()
                    shell = s = Shell(env, root)
                    action = 'pwd'
            s.run(action)
            s.type(b'git co')
            s.wait_for(b'git co')
            s.type(b'\x18\x02')
            s.wait_for(b'ghost=<>')
            s.type(b'\x15')
    finally:
        other.close()
        shell.close()
        cli(env, 'stop')


def check_import(env, root):
    home = root/'import'
    home.mkdir()
    state = home/'state'
    env = dict(env, HOME=str(home), ZDOTDIR=str(home), LMSUGGEST_HOME=str(state), LMSUGGEST_NO_PTY='1')
    (home/'.zshenv').write_text('unsetopt GLOBAL_RCS\n')
    (home/'.zshrc').write_text('eval "$(lmsuggest init zsh)"\nHISTFILE=$HOME/history\nPROMPT="AS> "\n')
    history = home/'history'
    history.write_bytes(b'echo before\necho bad\xff\necho after\necho multi\\\nbad\xff\\\n'
                        b'echo omitted\necho \xe6\x83\xb7\xa5\xe6\x83\xbc\xac\necho dangling\x83\n'
                        b'bad\xff\x83\\\necho fragment\nbad\xff\x83|\necho end\n')
    try:
        shell = Shell(env, home)
        shell.close()
        report = cli(env, 'doctor').stdout
        assert b'undecodable' in report and b'echo' not in report and b'read error' not in report, report
        with sqlite3.connect(state/'history.sqlite3') as db:
            def imported():
                return [r[0] for r in db.execute("select line from history where line like 'echo %' order by rowid")]
            assert imported() == ['echo before', 'echo after', 'echo 日本', 'echo end'], imported()
            cli(env, 'clear')
            history.write_text('echo not-reimported\n')
            Shell(env, home).close()
            assert not imported() and b'undecodable' not in cli(env, 'doctor').stdout
        cli(env, 'stop')
        env['LMSUGGEST_HOME'] = str(home/'failed-state')
        history.unlink()
        history.mkdir()
        Shell(env, home).close()
        report = cli(env, 'doctor').stdout
        assert b'read error' in report and b'undecodable' not in report, report
    finally:
        cli(env, 'stop')


def check_doctor(env, root):
    state = root/'doctor-state'
    model = root/'local.gguf'
    server = root/'llama-server'
    env = dict(env, LMSUGGEST_HOME=str(state), LMSUGGEST_MODEL=str(model),
               LMSUGGEST_LLAMA_SERVER=str(server), LMSUGGEST_STATS='1')

    def report(shell=None):
        text = shell.run('lmsuggest doctor') if shell else cli(env, 'doctor').stdout
        return ' '.join(text.decode().split())

    cold = report()
    assert 'daemon yes no no' in cold and 'llama-server no no no' in cold, cold
    assert 'GGUF model no - no' in cold and not state.exists(), cold
    model.touch()
    server.touch()
    try:
        cli(env, 'start')
        server.unlink()
        server.symlink_to(ZSH)
        stale = report()
        assert 'llama-server yes no no' in stale and 'GGUF model yes - no' in stale, stale
        cli(env, 'stop')
        cli(env, 'start')
        idle = report()
        assert 'llama-server yes no yes' in idle and 'GGUF model yes - yes' in idle, idle
        cli(env, 'stop')

        shell = Shell(dict(env, LMSUGGEST_MODEL=str(root/'absent')), root)
        try:
            active = report(shell)
            assert 'daemon yes yes yes' in active and 'zsh integration yes yes yes' in active, active
            assert 'capture (pty) yes yes yes' in active and 'stats yes yes yes' in active, active
            shell.run('lmsuggest-pause')
            paused = report(shell)
            assert 'zsh integration yes yes no' in paused and 'stats yes no yes' in paused, paused
            assert 'capture (pty) yes no yes' in paused, paused
        finally:
            shell.close()
    finally:
        cli(env, 'stop')


def measure_suggestion(shell, repeat, command='inventory list', prefix=b'inventory show ', suffix=b'worker-8fb9'):
    samples = []
    for i in range(20 if repeat else 1):
        if i:
            shell.run('\x15')
        shell.run(command)
        started = time.monotonic()
        shell.type(prefix)
        shell.wait_for(suffix)
        samples.append((time.monotonic() - started) * 1000)
    p95 = sorted(samples)[18] if repeat else samples[0]
    print(f'PTY after {command} ({len(samples)} samples): median {statistics.median(samples):.2f} ms, '
          f'p95 {p95:.2f} ms, max {max(samples):.2f} ms')
    if repeat:
        assert p95 <= 30, f'ghost text p95 exceeded 30 ms: {p95:.2f} ms'


def check_recovery(shell):
    shell.run("function make { print -r -- 'make: rustfmt: No such file or directory'; return 2; }")
    repeat = '--latency' in sys.argv
    measure_suggestion(shell, repeat, 'make verify', b'command -v r', b'ustfmt')
    inspect(shell, b'buffer=<command -v r> ghost=<ustfmt>')
    shell.run('\x15unfunction make')
    shell.run('command -v rustfmt')
    measure_suggestion(shell, repeat, 'true', b'command -v r', b'ustfmt')
    shell.run('\x15')


def check_ties(shell):
    cycle = b'\x18\x0e'
    inspect = b'\x18\x02'
    shell.run('docker ps')
    shell.type(b'docker logs ')
    shell.wait_for(b'buffer=<docker logs > ghost=<>')
    for name in (b'api-1', b'worker-2', b'api-1'):
        shell.type(cycle)
        shell.wait_for(name)
    shell.type(b'w')
    shell.wait_for(b'buffer=<docker logs w> ghost=<orker-2>')
    shell.type(b'\x18\x0c')
    shell.wait_for(b'buffer=<docker logs w> ghost=<orker-2>')
    shell.type(b'\x7f')
    shell.wait_for(b'buffer=<docker logs > ghost=<>')
    shell.type(cycle)
    shell.wait_for(b'api-1')
    shell.type(b'\x1b')
    assert select.select([shell.fd], [], [], 4)[0], 'Esc did not redraw'
    shell.type(inspect)
    shell.wait_for(b'buffer=<docker logs > ghost=<>')

    shell.type(b'\x15docker inspect ')
    shell.wait_for(b'buffer=<docker inspect > ghost=<>')
    shell.type(cycle)
    shell.wait_for(b'api-1')
    shell.type(inspect)
    shell.wait_for(b'buffer=<docker inspect > ghost=<api-1>')
    shell.type(b'\x1b[C')
    assert select.select([shell.fd], [], [], 4)[0], 'accept did not redraw'
    shell.type(inspect)
    shell.wait_for(b'buffer=<docker inspect api-1> ghost=<>')
    shell.run('\x15')


def check_branches(env, root):
    env = dict(env, LMSUGGEST_HOME=str(root/'branch-state'), GIT_PAGER='cat')
    repo = root/'branches'
    repo.mkdir()
    def git(*args, data=None):
        subprocess.run(['git', *args], cwd=repo, env=env, check=True, input=data,
                       stdout=subprocess.DEVNULL)
    git('init', '-q', '-b', 'main')
    git('-c', 'user.name=test', '-c', 'user.email=test@example.org',
        'commit', '-qm', 'base', '--allow-empty')
    git('branch', 'feature/login')
    for name in ('a!1', 'a!2', 'ab', 'ac'):
        git('branch', name)
    git('update-ref', '--stdin', data=b''.join(
        f'create refs/heads/bulk/{n} HEAD\n'.encode() for n in range(3000)))
    git('pack-refs', '--all')
    git('branch', 'feature/logout')
    git('worktree', 'add', '-q', '-b', 'busy/topic', str(root/'occupied'))
    git('worktree', 'add', '-q', '--detach', str(root/'linked'))
    sub = root/'linked/src'
    sub.mkdir()
    shell = Shell(env, sub)
    try:
        def local_job(s):
            s.type(b'scope logs job-')
            s.wait_for(b'local')
            inspect(s, b'buffer=<scope logs job-> ghost=<local>')
        # Queue an old-directory reply and try accepting before the next redraw.
        shell.run('function jump { _as_send predict $_AS_SESSION $_AS_ID "$_AS_CWD" "$BUFFER"; '
                  'builtin cd away && _as_accept; }; zle -N jump; bindkey "^Xj" jump')
        shell.run('function revisit { local dest=$PWD; cd / && cd "$dest" && _as_accept; }; '
                  'zle -N revisit; bindkey "^Xr" revisit')
        shell.run("function scope { print -l ID job-$2; }")
        shell.run('scope list local')
        shell.run('cd ..')
        local_job(shell)
        peer = Shell(env, sub)
        try:
            local_job(peer)
        finally:
            peer.close()
        subprocess.run(['git', 'init', '-q', root/'unrelated'], env=env, check=True)
        (root/'unrelated/nested').mkdir()
        (sub/'away').symlink_to(root/'unrelated/nested')
        for other in (repo, root/'occupied', root/'unrelated', root, sub/'away'):
            shell.run('\x15cd ' + str(other))
            shell.run('scope list foreign')
            shell.type(b'scope logs job-')
            shell.wait_for(b'foreign')
            assert b'#2 ' not in shell.run('\x15lmsuggest why')
            shell.run('cd ' + str(sub))
            local_job(shell)
        shell.type(b'\x18j')
        shell.wait_for(b'foreign')
        inspect(shell, b'buffer=<scope logs job-> ghost=<foreign>')
        (sub/'away').unlink()
        (sub/'away').symlink_to(sub)
        shell.type(b'\x18r')
        shell.wait_for(b'local')
        inspect(shell, b'buffer=<scope logs job-> ghost=<local>')
        shell.run('\x15cd ' + str(sub))
        local_job(shell)
        shell.run('\x15')
        for command, tail in [(b'git switch feature/logi', b'n'), (b'git checkout feature/logo', b'ut')]:
            shell.type(command)
            shell.wait_for(command + tail)
            inspect(shell, b'buffer=<' + command + b'> ghost=<' + tail + b'>')
            shell.type(b'\x15')
        shell.type(b'git switch a')
        shell.wait_for(b'git switch a')
        time.sleep(.05)
        inspect(shell, b'buffer=<git switch a> ghost=<>')
        shell.type(b'\x15git switch feature/log')
        shell.wait_for(b'feature/log')
        time.sleep(.05)
        inspect(shell, b'buffer=<git switch feature/log> ghost=<>')
        shell.run('\x15git branch --list feature/logout')
        shell.type(b'git switch feature/log')
        shell.wait_for(b'feature/logout')
        shell.run('\x15git switch feature/login')
        for command in (b'git checkout mai', b'git switch busy/t', b'git switch feature/logi'):
            shell.type(command)
            shell.wait_for(command)
            time.sleep(.05)
            inspect(shell, b'buffer=<' + command + b'> ghost=<>')
            shell.type(b'\x15')
        shell.run('git switch feature/logout')
        shell.run('git switch bulk/999')
        shell.run('git switch feature/login')
        shell.type(b'git checkout bulk/')
        shell.wait_for(b'bulk/999')
        inspect(shell, b'buffer=<git checkout bulk/> ghost=<999>')
        shell.run('\x15cd ../..')
        shell.type(b'git switch feature/logi')
        shell.wait_for(b'feature/logi')
        time.sleep(.05)
        inspect(shell, b'buffer=<git switch feature/logi> ghost=<>')
    finally:
        shell.close()
        cli(env, 'stop')


def check_paths(env, root):
    env = dict(env, LMSUGGEST_HOME=str(root/'path-state'), GIT_PAGER='cat')
    repo = root/'paths'
    repo.mkdir()
    subprocess.run(['git', 'init', '-q'], cwd=repo, env=env, check=True)
    for name in ('tracked file', 'before-rename', 'report'):
        (repo/name).write_text('original\n')
    subprocess.run(['git', 'add', '.'], cwd=repo, env=env, check=True)
    subprocess.run(['git', '-c', 'user.name=test', '-c', 'user.email=test@example.org',
                    'commit', '-qm', 'base'], cwd=repo, env=env, check=True)
    (repo/'tracked file').write_text('changed\n')
    for name in ('report ', 'notes:', 'intent.txt'):
        (repo/name).touch()
    subprocess.run(['git', 'add', '-N', 'intent.txt'], cwd=repo, env=env, check=True)
    subprocess.run(['git', 'mv', 'before-rename', 'after-rename'], cwd=repo, env=env, check=True)
    (repo/'my 日本').mkdir()
    (repo/"it's here").mkdir()
    (repo/'my 文".txt').touch()
    shell = Shell(env, repo)
    try:
        for prefix, suffix in [('cd my', "' 日本/'"), ("cd 'my ", "日本/'"),
                               ('cd "my ', '日本/"'), ('cd my\\', ' 日本/'),
                               ('cd my\\ ', '日本/'), ("cd 'it", "'\\''s here/'"),
                               ('cd it\\', "''s here/'")]:
            shell.type(prefix.encode())
            shell.wait_for(suffix.encode())
            shell.type(b'\x1b[C')
            shell.wait_for(suffix.encode())
            inspect(shell, f'buffer=<{prefix}{suffix}> ghost=<>'.encode())
            shell.type(b'\x15')
        (repo/'build output.tar.gz').touch()
        shell.run("function forge { print -r -- 'Artifact written to build output.tar.gz'; }")
        shell.run('forge build')
        for prefix, suffix in [(b'tar -tf ', b"'build output.tar.gz'"),
                               (b"tar -tf 'build ", b"output.tar.gz'"),
                               (b'tar -tf build\\ ', b'output.tar.gz')]:
            shell.type(prefix)
            shell.wait_for(suffix)
            inspect(shell, b'buffer=<' + prefix + b'> ghost=<' + suffix + b'>')
            shell.type(b'\x15')
            inspect(shell, b'buffer=<>')
        (repo/'build output.tar.gz').unlink()
        check_excluded(shell, b'tar -tf build')
        shell.run('git status --short')
        shell.type(b'git add my\\ ')
        shell.wait_for("'文\".txt'".encode())
        inspect(shell, "buffer=<git add my\\ > ghost=<'文\".txt'>".encode())
        for mode in ('--short', '--porcelain=v1'):
            shell.run('\x15git status ' + mode)
            shell.type(b'git add not')
            shell.wait_for(b'es:')
            inspect(shell, b'buffer=<git add not> ghost=<es:>')
        shell.run('\x15git status --porcelain=v2 --branch -uall')
        shell.type(b"git add 'tracked ")
        shell.wait_for(b"file'")
        inspect(shell, b"buffer=<git add 'tracked > ghost=<file'>")
        for prefix, suffix in [(b"git add 'rep", b"ort '"), (b'git add not', b'es:'), (b'git add int', b'ent.txt')]:
            shell.type(b'\x15' + prefix)
            shell.wait_for(suffix)
            inspect(shell, b'buffer=<' + prefix + b'> ghost=<' + suffix + b'>')
        shell.type(b'\x15git add my\\ ')
        shell.wait_for("'文\".txt'".encode())
        shell.type(b'\x15')
        check_excluded(shell, b'git add after-')
        (repo/'two words').touch()
        (repo/'after').touch()
        for word in ("'two words'", 'two\\ words'):
            shell.run('\x15git add ' + word + ' after')
            shell.type(('git add ' + word[:3]).encode())
            shell.wait_for(b'after')
            shell.type(b'\x1b[1;5C')
            shell.wait_for(b'after')
            inspect(shell, f'buffer=<git add {word}> ghost=< after>'.encode())
        (repo/'sub/sub').mkdir(parents=True)
        for parent in ('sub', 'sub/sub'):
            (repo/parent/'a file').touch()
        shell.run('\x15cd sub')
        for mode in ('--porcelain', '--short', '--porcelain=v2'):
            shell.run('git status ' + mode + ' -uall')
            shell.type(b"git add 'a ")
            shell.wait_for(b"file'")
            inspect(shell, b"buffer=<git add 'a > ghost=<file'>")
            shell.type(b'\x15')
        shell.run('git add "a file"')
        (repo/'sub/a file').write_text('more\n')
        shell.run('git status --porcelain=v2 -uall -- "a file"')
        shell.type(b"git add 'a ")
        shell.wait_for(b"file'")
        inspect(shell, b"buffer=<git add 'a > ghost=<file'>")
        shell.type(b'\x15')
        shell.run('git status --porcelain -uall -- "a file"')
        shell.type(b'git add sub/')
        shell.wait_for(b'git add sub/')
        time.sleep(.05)
        inspect(shell, b'buffer=<git add sub/> ghost=<>')
        (repo/'日本').mkdir()
        (repo/'日本/local file').touch()
        shell.run('\x15cd ../日本')
        shell.run('git status --porcelain=v1 -uall')
        shell.type(b"git add 'local ")
        shell.wait_for(b"file'")
        inspect(shell, b"buffer=<git add 'local > ghost=<file'>")
        (repo/'dangling').symlink_to('missing')
        (repo/'日本/dangling').touch()
        shell.run('\x15git config status.relativePaths false')
        (repo/'日本/root relative').touch()
        shell.run('git status --porcelain=v2 -uall -- "root relative"')
        shell.type(b"git add 'root ")
        shell.wait_for(b"relative'")
        inspect(shell, b"buffer=<git add 'root > ghost=<relative'>")
        shell.type(b'\x15')
        shell.run('git status --short -uall -- ../dangling')
        shell.type(b'git add dang')
        shell.wait_for(b'git add dang')
        time.sleep(.05)
        inspect(shell, b'buffer=<git add dang> ghost=<>')
    finally:
        shell.close()
        cli(env, 'stop')


def check_transfer(shell):
    shell.run('function vim { print editor-screen; [[ $1 != failed.py ]]; }')
    shell.run('function python { return 0; }')
    for name in ('a', 'b'):
        shell.run('vim '+name+'.py')
        shell.run('python '+name+'.py')
    shell.run('vim c.py')
    shell.type(b'python ')
    shell.wait_for(b'c.py')
    inspect(shell, b'buffer=<python > ghost=<c.py>')
    shell.run("\x15vim \"my 日本's.py\"")
    for prefix, suffix in [("python 'my ", "日本'\\''s.py'"), ('python "my ', "日本's.py\""),
                           ("python my\\", " '日本'\\''s.py'"), ("python my\\ ", "'日本'\\''s.py'")]:
        shell.type(prefix.encode())
        # Adjacent cases render identical text but split it at different cursors.
        shell.wait_for(f'buffer=<{prefix}> ghost=<{suffix}>'.encode())
        shell.type(b'\x1b[C')
        shell.wait_for(suffix.encode())
        inspect(shell, f'buffer=<{prefix}{suffix}> ghost=<>'.encode())
        shell.type(b'\x15')
    shell.run('\x15vim failed.py')
    shell.type(b'python f')
    shell.wait_for(b'python f')
    inspect(shell, b'buffer=<python f> ghost=<>')
    shell.run('\x15unfunction vim python')
    shell.run('true a.py')
    shell.run(': a.py')
    shell.run('true b.py')
    shell.type(b': ')
    shell.wait_for(b'a.py')  # One example: fall back to history.
    shell.type(b'\x1b[C\x15: b.py\r')
    shell.wait_for(b'AS> ')
    shell.run('true c.py')
    shell.type(b': ')
    shell.wait_for(b'a.py')  # Edited acceptance must not reinforce the rule.
    shell.run('\x15: c.py')
    shell.run("true 'new name.py'")
    shell.type(b': ')
    shell.wait_for(b"'new name.py'")
    shell.type(b'\x18\x05')
    shell.wait_for(b'argument reuse')
    shell.run('\x15')
    # Give history a unique leader without rewarding the earlier edited acceptance.
    shell.run(': a.py')
    shell.run('true gap.py')
    shell.run(' echo skip')
    shell.type(b': ')
    shell.wait_for(b'a.py')
    shell.run('\x15')


def check_command_names(env, root):
    env = dict(env, LMSUGGEST_HOME=str(root/'names-state'), LMSUGGEST_NO_PTY='1')
    tools = root/'local-tools'
    tools.mkdir()
    tool = tools/'zzdynamictool'
    def install():
        tool.write_text('#!/bin/sh\nexit 0\n')
        tool.chmod(0o755)
    def available():
        shell.type(b'zzdynamic')
        shell.wait_for(b'tool')
        inspect(shell, b'buffer=<zzdynamic> ghost=<tool>')
        shell.run('\x15')
    def absent(client):
        client.type(b'zzdynamic')
        client.wait_for(b'zzdynamic')
        inspect(client, b'buffer=<zzdynamic> ghost=<>')
        why = client.run('\x15lmsuggest why')
        assert b'No eligible candidates.' in why, why
    shell, peer = Shell(env, root), Shell(env, root)
    try:
        shell.run('alias zzdynamictool="echo alias-body"')
        available()
        absent(peer)
        shell.run('unalias zzdynamictool')
        absent(shell)
        install()
        # A malformed neighbour must not disconnect this shell. The remaining
        # executable names span more than one daemon frame.
        for name in [os.fsdecode(b'bad-\xff')] + [f'zzbulk{i:04}-' + 'x'*180 for i in range(720)]:
            (tools/name).hardlink_to(tool)
        shell.run('export PATH="$PWD/local-tools:$PATH"')
        available()
        shell.run('alias zzdynamictool="echo shadow"')
        available()
        shell.run('unalias zzdynamictool')
        tool.unlink()
        shell.run('rehash')
        absent(shell)
        install()
        shell.run('rehash')
        available()
        absent(peer)
        shell.run('path[1]=()')
        absent(shell)
    finally:
        shell.close()
        peer.close()
        cli(env, 'stop')


def check_refill(env, root):
    env = dict(env, LMSUGGEST_HOME=str(root/'refill-state'), LMSUGGEST_NO_PTY='1')
    # Equal timestamps keep ties deterministic even across a wall-clock second.
    home = root/'refill'
    home.mkdir()
    env = dict(env, HOME=str(home), ZDOTDIR=str(home))
    (home/'.zshenv').write_text('unsetopt GLOBAL_RCS\n')
    (home/'.zshrc').write_text(r'''source "$HOME/../.zshrc"
function refresh_list { _as_send capture $_AS_SESSION $_AS_SEQ '"unrelated"'; }
function observe_list {
  _as_read "$@"
  if [[ $BUFFER == 'echo refill-' && $_AS_MANUAL -gt 0 && -n $POSTDISPLAY ]]; then inspect_line; fi
  if [[ $BUFFER == 'git sta' && $#_AS_LINES -eq 2 ]]; then inspect_line; fi
}
zle -N refresh_list
zle -N .lmsuggest-read observe_list
bindkey '^Xr' refresh_list
''')
    readers = ('head -n 5 ', 'tail --lines=3 ', 'less ', 'grep -n needle ')
    (home/'history').write_text(''.join(f'echo tied-refill-{name}\n' for name in ('alpha', 'beta', 'gamma', 'delta'))
                                + ''.join(f'echo page-{i:02}\n' for i in range(14))
                                + 'git stash list\ngit stash show\n'
                                + 'cat docker-compose.yml\n' * 3
                                + 'cat missing-a\ncat missing-b\n' * 2 + "cat 'local file'\n"
                                + ''.join(f'{prefix}report.log\n' for prefix in readers)
                                + 'cp report.log new.log\ntouch new.log\n')
    plain = Shell(env, root)
    try:
        # Imported history has no directory. Check the shell's cwd, not the daemon's.
        (root/'local file').touch()
        plain.run('ls')
        plain.type(b'cat ')
        plain.wait_for(b"'local file'")
        inspect(plain, b"buffer=<cat > ghost=<'local file'>")
        plain.run('\x15')
        check_excluded(plain, b'cat docker')
        assert b'No eligible candidates' in plain.run('lmsuggest why')
        (root/'docker-compose.yml').touch()
        plain.type(b'cat ')
        plain.wait_for(b'docker-compose.yml')
        inspect(plain, b'buffer=<cat > ghost=<docker-compose.yml>')
        plain.run('\x15')
        for prefix in (*readers, 'cp '):
            check_excluded(plain, prefix.encode())
        (root/'report.log').touch()
        for prefix, suffix in [*((p, 'report.log') for p in readers), ('cp ', 'report.log new.log'),
                               ('touch ', 'new.log')]:
            plain.type(prefix.encode())
            plain.wait_for(suffix.encode())
            inspect(plain, f'buffer=<{prefix}> ghost=<{suffix}>'.encode())
            plain.run('\x15')
        (root/'report.log').unlink()
        check_excluded(plain, b'less ')
        check_excluded(plain, b'cp rep')
        assert b'No eligible candidates' in plain.run('lmsuggest why')
        for count, name in enumerate(('last', 'keep', 'hide-c', 'hide-b', 'hide-a'), 1):
            for _ in range(count):
                plain.run('echo refill-' + name)
        for count, line in enumerate(('print public-fourth', 'printf third', 'printf second', 'printf first'), 1):
            for _ in range(count):
                plain.run(line)
    finally:
        plain.close()
    shell = Shell(dict(env, HISTORY_IGNORE='echo refill-*?', LMSUGGEST_STATS='1'), root)
    try:
        check_excluded(shell, b'echo refill-')
        assert b'No eligible candidates' in shell.run('lmsuggest why')
        assert b'No displays' in cli(env, 'stats').stdout
        shell.run("HISTORY_IGNORE='echo refill-hide-*'")
        shell.type(b'echo refill-')
        shell.wait_for(b'keep')
        shell.type(b'\x18\x0e')
        shell.wait_for(b'last')
        shell.type(b'\x18\x0e')
        shell.wait_for(b'keep')
        why = shell.run('\x15lmsuggest why')
        assert b'#2 ' in why and b'#3 ' not in why, why
        shell.run("HISTORY_IGNORE='echo refill-hide-[ab]'")
        shell.run('true')
        shell.type(b'echo refill-')
        shell.wait_for(b'hide-c')
        for expected in (b'keep', b'last'):
            shell.type(b'\x18\x0e')
            shell.wait_for(expected)
        shell.type(b'\x18r')
        shell.wait_for(b'ghost=<last>')
        shell.type(b'\x18\x0e')
        shell.wait_for(b'hide-c')
        shell.run("\x15HISTORY_IGNORE='echo tied-refill-alpha'")
        shell.type(b'echo tied-refill-')
        shell.wait_for(b'echo tied-refill-')
        time.sleep(.05)
        inspect(shell, b'buffer=<echo tied-refill-> ghost=<>')
        shell.type(b'\x18\x0e')
        shell.wait_for(b'beta')
        shell.run("\x15LMSUGGEST_PRIVATE_COMMANDS=printf")
        shell.type(b'prin')
        shell.wait_for(b'public-fourth')
        why = shell.run('\x15lmsuggest why')
        assert b'#1 ' in why and b'#2 ' not in why, why
        shell.run("HISTORY_IGNORE='echo page-(0?|1[0-2])'")
        shell.type(b'echo page-')
        shell.wait_for(b'13')
        shell.run("\x15HISTORY_IGNORE='git stash *'")
        shell.type(b'git sta')
        shell.wait_for(b'tus')
        why = shell.run('\x15lmsuggest why')
        assert b'read-only Git subcommand' in why and b'#2 ' not in why, why
        shell.run("HISTORY_IGNORE='git stash show'")
        shell.type(b'git sta')
        shell.wait_for(b'sh list')
        why = shell.run('\x15lmsuggest why')
        assert b'#1 ' in why and b'#2 ' not in why, why
        shell.run("HISTORY_IGNORE='git status'")
        shell.type(b'git sta')
        shell.wait_for(b'buffer=<git sta> ghost=<>')
        why = shell.run('\x15lmsuggest why')
        assert b'Top score tied' in why and b'#2 ' in why, why
        shell.run("HISTORY_IGNORE='git sta?*'")
        check_excluded(shell, b'git sta')
        assert b'No eligible candidates' in shell.run('lmsuggest why')
        shell.run("HISTORY_IGNORE='git stash *'")
        shell.type(b'git sta')
        shell.wait_for(b'tus')
        shell.type(b'\x1b')
        assert select.select([shell.fd], [], [], 4)[0]
        shell.run('\x15')
        check_excluded(shell, b'git sta')
    finally:
        shell.close()
        cli(env, 'stop')


def check_refresh(env, root):
    root.mkdir()
    env = dict(env, HOME=str(root), ZDOTDIR=str(root), LMSUGGEST_HOME=str(root/'state'),
               LMSUGGEST_STATS='1', LMSUGGEST_NO_PTY='1')
    (root/'.zshenv').write_text('unsetopt GLOBAL_RCS\n')
    (root/'.zshrc').write_text(r'''source "$HOME/../.zshrc"
function initial_rows {
  _as_send capture $_AS_SESSION 3 '"NAMES\nalpha"'
  _as_send capture $_AS_SESSION 2 '"NAMES\nbeta"'
  zle -M 'rows sent'
}
function extra_row { _as_send capture $_AS_SESSION 1 '"NAMES\ngamma"'; }
function inspect_line { zle -M "buffer=<$BUFFER> ghost=<$POSTDISPLAY> choices=<$#_AS_LINES>"; }
function racing_cycle {
  # Queue the refresh before the selection without letting ZLE read it first.
  _as_send capture $_AS_SESSION 1 '"NAMES\ngamma"'
  _as_cycle
}
zle -N racing_cycle
bindkey '^X4' racing_cycle
function remove_row { _as_send capture $_AS_SESSION 2 '"NAMES\ndelta"'; }
zle -N initial_rows
zle -N extra_row
zle -N remove_row
bindkey '^X1' initial_rows
bindkey '^X2' extra_row
bindkey '^X3' remove_row
''')
    try:
        shell = Shell(env, root)
        for _ in range(3):
            shell.run('docker ps')
        shell.type(b'\x181')
        shell.wait_for(b'rows sent')
        shell.type(b'docker logs ')
        shell.wait_for(b'ghost=<alpha>')
        shell.type(b'\x18\x0e')
        shell.wait_for(b'beta')
        shell.type(b'\x182')
        shell.wait_for(b'ghost=<beta>')
        shell.type(b'\x183')
        shell.wait_for(b'ghost=<>')
        shell.type(b'\x18\x0e')
        shell.wait_for(b'alpha')
        shell.run('\x15')
        shell.close()
        report = cli(env, 'stats').stdout
        assert b'context\t2\t' in report, report
        untracked = Shell(dict(env, LMSUGGEST_STATS='0'), root)
        for _ in range(3):
            untracked.run('docker ps')
        untracked.type(b'\x181')
        untracked.wait_for(b'rows sent')
        untracked.type(b'docker logs ')
        untracked.wait_for(b'ghost=<alpha>')
        untracked.type(b'\x184')
        untracked.wait_for(b'ghost=<beta> choices=<3>')
        untracked.type(b'\x18\x0e')
        untracked.wait_for(b'gamma')
        untracked.run('\x15')
        untracked.close()
    finally:
        cli(env, 'stop')


def check_patterns(env, root):
    root.mkdir()
    env = dict(env, HOME=str(root), LMSUGGEST_HOME=str(root/'state'), LMSUGGEST_STATS='1')
    try:
        shell = Shell(env, root)
        shell.run('true log')
        for state in (b'pending', b'active'):
            shell.type(b'true l')
            shell.wait_for(b'og')
            shell.type(b'\x1b[C --oneline\r')
            shell.wait_for(b'AS> ')
            report = shell.run('lmsuggest patterns')
            assert state in report and b'true log -> true log --oneline' in report, report
        shell.type(b'true l')
        shell.wait_for(b'og --oneline')
        shell.type(b'\x18\x05')
        shell.wait_for(b'personal pattern')
        shell.type(b'\x1b[C\r')
        shell.wait_for(b'AS> ')
        shell.type(b'true l')
        shell.wait_for(b'og --oneline')
        shell.type(b'\x1b')
        assert select.select([shell.fd], [], [], 4)[0]
        shell.run('\x15lmsuggest why')
        untracked = Shell(dict(env, LMSUGGEST_STATS='0'), root)
        untracked.type(b'true l')
        untracked.wait_for(b'og --oneline')
        untracked.type(b'\x1b[C --graph\r')
        untracked.wait_for(b'AS> ')
        untracked.close()
        with sqlite3.connect(root/'state'/'history.sqlite3') as db:
            assert db.execute("select origin from history where line='true log --oneline --graph'").fetchone() == ('edited',)
        shell.run('lmsuggest forget-patterns')
        assert b'true log ->' not in shell.run('lmsuggest patterns')
        shell.close()
        report = cli(env, 'stats').stdout
        assert b'personal\t2\t1\t0\t1\t0\t50.0%' in report, report
        print(report.decode())
    finally:
        cli(env, 'stop')


def check_why(env, root):
    root.mkdir()
    state = root/'state'
    env = dict(env, HOME=str(root), LMSUGGEST_HOME=str(state))
    try:
        shell = Shell(env, root)
        other = Shell(env, root)
        for _ in range(2):
            shell.run('pwd')
            shell.run('true first')
        shell.run('true follower')
        shell.run('pwd')
        shell.type(b'true f')
        shell.wait_for(b'irst')
        shell.type(b'\x1b')
        assert select.select([shell.fd], [], [], 4)[0]
        result = shell.run('\x15lmsuggest why')
        assert b'#1 project transition' in result and b'#2 project history' in result, result
        assert b'frequency=+' in result and b'project=+12 previous=+20 (matches=2)' in result, result
        assert b'feedback=+0' in result and b'follower' not in result, result

        # The previous explanation is a snapshot, not a query of today's weights.
        shell.type(b'true f')
        shell.wait_for(b'irst')
        result = shell.run('\x15lmsuggest why')
        assert b'feedback=-6' in result, result
        other.type(b'l')
        other.wait_for(b'l')
        other.type(b'm')
        other.wait_for(b'm')
        assert b'No recent prediction' in other.run('suggest why')

        shell.run('docker ps')
        shell.type(b'docker logs ')
        shell.wait_for(b'buffer=<docker logs > ghost=<>')
        result = shell.run('\x15lmsuggest why')
        assert b'Top score tied' in result and b'#2 container' in result, result
        assert b'api-1' not in result and b'delete' not in result, result
        other.type(b'docker logs w')
        other.wait_for(b'orker-2')
        result = other.run('\x15lmsuggest why')
        assert b'same project context' in result and b'worker-2' not in result, result
        assert b'Top score tied' in shell.run('lmsuggest why')

        shell.type(b'docker logs d\x18\x02')
        shell.wait_for(b'buffer=<docker logs d> ghost=<>')
        result = shell.run('\x15lmsuggest why')
        assert b'No eligible candidates' in result and b'Filtered' in result, result
        assert b'delete' not in result, result
        shell.run('lmsuggest-pause')
        assert b'No recent prediction' in shell.run('lmsuggest why')
        cli(env, 'clear')
        assert b'No recent prediction' in other.run('lmsuggest why')
        other.close()
        shell.close()
    finally:
        if (state/'daemon.sock').exists():
            cli(env, 'stop')


def check_columns(shell, root):
    shell.run('mycli list')
    shell.run('mycli logs 841')
    shell.run('mycli list')
    shell.run('mycli logs 852')
    shell.run('mycli list')
    shell.type(b'mycli logs ')
    shell.wait_for(b'927')
    shell.type(b'\x18\x05')
    shell.wait_for(b'learned column')
    shell.run('\x15')
    assert (root/'list-count').read_text().splitlines() == ['list'] * 3


def check_coverage(env, root):
    home = root/'coverage'
    home.mkdir()
    state = home/'state'
    env = dict(env, HOME=str(home), ZDOTDIR=str(home), LMSUGGEST_HOME=str(state),
               LMSUGGEST_NO_PTY='1', LMSUGGEST_STATS='1')
    (home/'.zshenv').write_text('unsetopt GLOBAL_RCS\n')
    (home/'.zshrc').write_text('source "$HOME/../.zshrc"\n')
    (home/'history').write_text('echo single\necho tie-a\necho tie-b\n')

    def coverage(*args):
        text = subprocess.check_output([BIN, 'stats', '--coverage', *args], env=env).decode()
        lines = text.splitlines()
        return [dict(zip(lines[0].split('\t'), row.split('\t'))) for row in lines[1:] if not row.startswith('#')]

    shell = Shell(env, home)
    try:
        # Wait for ZLE on each blank line so queued input cannot coalesce it.
        inspect(shell, b'buffer=<>')
        shell.type(b'echo si')
        shell.wait_for(b'ngle')
        shell.type(b'\x0c')
        shell.wait_for(b'ngle')
        shell.type(b'\x1b[C')
        inspect(shell, b'buffer=<echo single> ghost=<>')
        shell.run('')
        inspect(shell, b'buffer=<>')
        shell.type(b'never-stored-xyz')
        shell.wait_for(b'never-stored-xyz')
        shell.type(b'\x1b[D')
        inspect(shell, b'buffer=<never-stored-xyz> ghost=<>')
        shell.type(b'\x03')
        shell.wait_for(b'AS> ')
        inspect(shell, b'buffer=<>')
        row, = coverage()
        assert (row['opportunities'], row['displayed'], row['coverage'], row['net_saved'],
                row['net_per_opportunity']) == ('5', '1', '20.0%', '3', '0.600'), row
        shell.type(b'echo tie-')
        shell.wait_for(b'echo tie-')
        time.sleep(.05)
        # Another client cancels the job, but ZLE still has the choices.
        subprocess.run([BIN, 'forget-patterns'], env=env, cwd=home, check=True, capture_output=True)
        for suffix in (b'a', b'b', b'a'):
            shell.type(b'\x18\x0e')
            shell.wait_for(suffix)
        shell.type(b'\x03')
        shell.wait_for(b'AS> ')
        inspect(shell, b'buffer=<>')
        before, = coverage('--periods', '--config')
        assert before['opportunities'] == '7' and before['displayed'] == '2', before
        assert before['net_saved'] == '-3' and before['policy'] == 'control', before
        for initial, edit, final in [
            (b'echo sk-abcdefghijkl', b'', b'echo sk-abcdefghijkl'),
            (b'echo akey', b'\x1b[D' * 3 + b'pi', b'echo apikey'),
        ]:
            shell.type(initial)
            inspect(shell, b'buffer=<' + initial + b'>')
            if edit:
                shell.type(edit)
                inspect(shell, b'buffer=<' + final + b'> ghost=<>')
            shell.type(b'\x03')
            shell.wait_for(b'AS> ')
            inspect(shell, b'buffer=<>')
            assert coverage('--periods', '--config') == [before]
        shell.run('echo secret-value')
        shell.run('lmsuggest-pause')
        shell.run('echo paused')
        shell.run('lmsuggest-resume')
        assert coverage('--config', '--periods') == [before]
        shell.run('lmsuggest-pause')
        shell.close()
        shell = Shell(dict(env, LMSUGGEST_STATS='0'), home)
        shell.run('true')
        shell.close()
        shell = Shell(dict(env, LMSUGGEST_PRIVATE_COMMANDS='echo', LMSUGGEST_SELECT='1'), home)
        shell.run('echo private')
        shell.run('time echo private')
        assert coverage('--periods', '--config') == [before]
        inspect(shell, b'buffer=<>')
        shell.run('true')
        rows = coverage('--config')
        assert {r['policy'] for r in rows} == {'control', 'selection'}, rows
        with sqlite3.connect(state/'history.sqlite3') as db:
            assert 'never-stored-xyz' not in '\n'.join(db.iterdump())
        cli(env, 'clear')
        assert not coverage('--periods')
    finally:
        shell.close()
        cli(env, 'stop')


def check_stats(env, root):
    root.mkdir()
    state = root/'state'
    env = dict(env, HOME=str(root), LMSUGGEST_HOME=str(state), LMSUGGEST_STATS='1',
               LMSUGGEST_VECTORS=str(root/'absent-vectors'))
    state.mkdir(mode=0o700)
    with sqlite3.connect(state/'history.sqlite3') as db:
        db.executescript('''
            CREATE TABLE usage(source TEXT, micros INTEGER, shown INTEGER, full INTEGER, partial INTEGER,
                rejected INTEGER, edited INTEGER, saved INTEGER, PRIMARY KEY(source,micros)) WITHOUT ROWID;
            INSERT INTO usage VALUES('model',2000,3,1,0,0,0,2);
            CREATE TABLE feedback(key BLOB PRIMARY KEY, weight INTEGER);
            INSERT INTO feedback VALUES(zeroblob(32),5);
        ''')
    legacy = subprocess.check_output([BIN, 'stats', '--coverage'], env=env).splitlines()
    assert not [line for line in legacy[1:] if not line.startswith(b'#')], legacy
    (root/'history').write_text('echo alpha\necho bravo\necho charlie more\necho delta\n'
                                'echo foxtrot\necho golf\necho hidden\n')
    try:
        shell = Shell(env, root)
        shell.type(b'echo a')
        shell.wait_for(b'lpha')
        shell.type(b'\x0c')  # Redisplay the same ghost text.
        shell.wait_for(b'lpha')
        shell.type(b'\x1b[C\r')
        shell.wait_for(b'AS> ')
        shell.type(b'echo b')
        shell.wait_for(b'ravo')
        shell.type(b'\x1b[C2\r')
        shell.wait_for(b'AS> ')
        shell.type(b'echo c')
        shell.wait_for(b'harlie more')
        shell.type(b'\x1b[1;5C\r')
        shell.wait_for(b'AS> ')
        shell.type(b'echo d')
        shell.wait_for(b'elta')
        shell.type(b'\x1b')
        assert select.select([shell.fd], [], [], 4)[0]
        shell.run('\x15')
        shell.type(b'echo f')
        shell.wait_for(b'oxtrot')
        shell.run('urther')
        shell.type(b'echo g')
        shell.wait_for(b'olf')
        shell.type(b'\x1b')
        assert select.select([shell.fd], [], [], 4)[0]
        shell.type(b'\x03')
        shell.wait_for(b'AS> ')
        shell.type(b'echo h')
        shell.wait_for(b'idden')
        # Inspect ZLE state: syntax highlighting can split the echoed input across redraws.
        shell.type(b' secret\x18\x02')
        shell.wait_for(b'buffer=<echo h secret> ghost=<>')
        shell.type(b'\x03')
        shell.wait_for(b'AS> ')
        shell.type(b'echo h')
        shell.wait_for(b'idden')
        shell.run(' secret')
        shell.run('lmsuggest-pause')
        shell.run('echo hidden')
        shell.run('lmsuggest-resume')
        check_ties(shell)
        check_columns(shell, root)
        shell.close()
        report = cli(env, 'stats').stdout.decode()
        rows = {row[0]: row[1:] for row in (line.split('\t') for line in report.splitlines()[1:])}
        assert rows['history'][:7] == ['6', '2', '1', '2', '1', '50.0%', '9'], report
        assert rows['history'][-3:] == ['6', '1', '8'], report
        periods = subprocess.check_output([BIN, 'stats', '--periods'], env=env).decode()
        assert '\tcontrol\t' in periods and 'insufficient' in periods, periods
        configs = subprocess.check_output([BIN, 'stats', '--config'], env=env).decode()
        assert 'disabled\tdisabled\tdisabled\tcontrol\t12\t33.3%' in configs, configs
        assert 'insufficient' in configs and str(root) not in configs and 'alpha' not in configs
        assert 'legacy displays without configuration: 3' in configs, configs
        fallback = Shell(dict(env, LMSUGGEST_WORK='embedding'), root)
        fallback.type(b'echo a')
        fallback.wait_for(b'lpha')
        fallback.run('\x1b[C')
        fallback.close()
        configs = subprocess.check_output([BIN, 'stats', '--config'], env=env).decode()
        assert '\tembedding:unused\tcontrol\t' in configs, configs
        joint = subprocess.check_output([BIN, 'stats', '--periods', '--config'], env=env)
        assert b'without dated configuration: 3' in joint and b'insufficient' in joint, joint
        # The cycled "api-1" was accepted but its five characters were discarded.
        assert rows['context'][-2:] == ['0', '-12'], report
        assert rows['context'][:7] == ['5', '1', '0', '1', '0', '20.0%', '-7'], report
        assert rows['column'][:4] == ['1', '0', '0', '0'], report
        assert 0 < float(rows['history'][7]) <= float(rows['history'][8]), report
        shell = Shell(env, root)
        try:
            for selected in ('east', 'west'):
                shell.run('fleet list')
                shell.run('fleet logs ' + selected)
            shell.run('fleet list')
            shell.type(b'fleet logs ')
            shell.wait_for(b'buffer=<fleet logs > ghost=<>')
            shell.type(b'\x18\x0e')
            shell.wait_for(b'blue-91')
            shell.type(b'\x18\x0e')
            shell.wait_for(b'green-84')
            shell.type(b'b')
            shell.wait_for(b'buffer=<fleet logs b> ghost=<lue-91>')
        finally:
            shell.close()
        with sqlite3.connect(state/'history.sqlite3') as db:
            origins = dict(db.execute('select line,origin from history where status is not null'))
            assert origins['echo alpha'] == origins['echo charlie'] == 'accepted', origins
            assert origins['echo bravo2'] == 'edited' and origins['echo further'] == 'typed', origins
            assert 'echo hidden' not in origins and 'echo h secret' not in origins
            dump = '\n'.join(db.iterdump())
            assert 'worker-2' not in dump and 'only-in-output' not in dump
            assert 'mycli logs 927' not in dump
            assert 'blue-91' not in dump and 'green-84' not in dump
        cli(env, 'clear')
        assert b'No displays' in cli(env, 'stats').stdout
        cleared = subprocess.check_output([BIN, 'stats', '--periods'], env=env).splitlines()
        assert not [line for line in cleared if line[:1].isdigit()], cleared
        assert len(subprocess.check_output([BIN, 'stats', '--config'], env=env).splitlines()) == 2
        assert len(subprocess.check_output([BIN, 'stats', '--periods', '--config'], env=env).splitlines()) == 2
        shell = Shell(env, root)
        try:
            # Keep output-derived candidates out of these project-history counts.
            for line in ('true azure', 'true brave', 'true coral day', 'true dusk'):
                shell.run(line)
            for prefix, suffix, keys in [
                (b'a', b'zure', b'\x1b[C\x7f\r'),
                (b'b', b'rave', '\x1b[C\x7f\x1b[200~京都\x1b[201~\r'.encode()),
                (b'c', b'oral day', b'\x1b[1;5C more\r'),
                (b'd', b'usk', b'\x03'),
            ]:
                shell.type(b'true '+prefix)
                shell.wait_for(suffix)
                if keys == b'\x03':
                    shell.type(b'\x1b[C')
                    inspect(shell, b'buffer=<true dusk>')
                shell.type(keys)
                shell.wait_for(b'AS> ')
        finally:
            shell.close()
        report = cli(env, 'stats').stdout.decode()
        project = next(row.split('\t') for row in report.splitlines() if row.startswith('project\t'))
        # Three executed acceptances save 9, cost 1 deletion + 1 replacement (1+2).
        assert project[-2:] == ['4', '4'], report
    finally:
        if (state/'daemon.sock').exists():
            cli(env, 'stop')


def check_tmux(env, root):
    if not shutil.which('tmux'):
        return
    root.mkdir()
    env = dict(env, HOME=str(root), ZDOTDIR=str(root), LMSUGGEST_HOME=str(root/'state'))
    (root/'.zshenv').write_text('unsetopt GLOBAL_RCS\n')
    (root/'.zshrc').write_text(r'''eval "$(lmsuggest init zsh)"
PROMPT='AS> '
function inventory { print -l NAME worker-8fb9; }
function ready { tmux wait-for -S ready; }
precmd_functions+=(ready)
function observe {
  _as_read "$@"
  if [[ $BUFFER == 'inventory show ' && $POSTDISPLAY == worker-8fb9 ]]; then
    tmux wait-for -S suggested
  fi
}
zle -N .lmsuggest-read observe
''')

    def tmux(*args):
        return subprocess.check_output(['tmux', '-S', str(root/'mux'), '-f', '/dev/null', *args],
                                       cwd=root, env=env, text=True, timeout=4).strip()

    tmux('new-session', '-d', ZSH, '-i')
    try:
        tmux('wait-for', 'ready')
        tmux('pipe-pane', 'cat >/dev/null')
        title = tmux('display-message', '-p', '#{pane_title}')

        def submit(line):
            tmux('send-keys', line, 'Enter')
            tmux('wait-for', 'ready')

        def doctor(expected):
            submit('lmsuggest doctor')
            report = tmux('capture-pane', '-pJ', '-S', '-100').rsplit('AS> lmsuggest doctor', 1)[-1]
            assert f'Native pane: startup=ok last_read={expected}' in report, report
            assert 'worker-8fb9' not in report and 'inventory list' not in report

        doctor('unmeasured')
        submit('inventory list')
        doctor('ok')
        submit('export saved=$TMUX_PANE; export TMUX_PANE=%999999')
        submit('inventory list')
        doctor('failed')
        submit('export TMUX_PANE=$saved')
        submit('inventory list')
        doctor('ok')
        submit('true')
        doctor('no-output-or-boundary')
        assert tmux('display-message', '-p', '#{pane_title}') == title
        submit('cd ..')
        submit('inventory list')
        tmux('send-keys', 'inventory show ')
        tmux('wait-for', 'suggested')
        assert tmux('display-message', '-p', '#{pane_current_path}:#{pane_pipe}') == f'{root.parent}:1'
    finally:
        tmux('kill-server')
        if (root/'state/daemon.sock').exists():
            cli(env, 'stop')


def main(root):
    state = root/'state'
    env = dict(os.environ, HOME=str(root), ZDOTDIR=str(root), TERM='xterm-256color',
               LMSUGGEST_HOME=str(state), LMSUGGEST_MODEL=str(root/'absent'),
               PATH=f'{BIN.parent}:{os.environ["PATH"]}')
    for key in ('TMUX', 'TMUX_PANE', 'HERDR_ENV', 'HERDR_PANE_ID', 'KITTY_WINDOW_ID',
                'HC_TERMINAL_ID', 'HC_TERMINAL_SOCKET', 'WEZTERM_PANE', 'TERM_PROGRAM'):
        env.pop(key, None)
    env.pop('LMSUGGEST_NO_PTY', None)
    env.pop('LMSUGGEST_PTY', None)
    env.pop('LMSUGGEST_STATS', None)
    state.mkdir(mode=0o700)
    with (state/'startup.lock').open('w') as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        blocked = subprocess.run([BIN, 'start'], env=env, timeout=3, capture_output=True)
        assert blocked.returncode and b'daemon lock timeout' in blocked.stderr, blocked
    # Skip system-wide compinit prompts in both the outer and PTY shells.
    (root/'.zshenv').write_text('unsetopt GLOBAL_RCS\n')
    (root/'history').write_text(': 1734567890:0;echo preexisting argument\n')
    (root/'.zshrc').write_text('''eval "$(lmsuggest init zsh)"
print init >> $HOME/initializations
HISTFILE=$HOME/history
HISTSIZE=200
SAVEHIST=200
setopt inc_append_history
unsetopt prompt_sp
PROMPT='AS> '
[[ -z ${LMSUGGEST_TEST_HIGHLIGHT-} ]] || source "$LMSUGGEST_TEST_HIGHLIGHT"
function inventory { print -r -- 'NAME'; print -r -- 'worker-8fb9'; }
typeset -gi list_count=0
function mycli {
  [[ $1 == list ]] || return 0
  print list >> $HOME/list-count
  case $(( ++list_count )) in
    1) print -l 'ID NAME' '841 api' ;;
    2) print -l 'NAME ID' 'queue 852' ;;
    3) print -l 'ID NAME' '927 only-in-output' ;;
  esac
}
typeset -gi fleet_count=0
function fleet {
  [[ $1 == list ]] || return 0
  case $(( ++fleet_count )) in
    1) print -r -- '[{"id":1,"node":"east"},{"id":2,"node":"other"}]' ;;
    2) print -r -- '[{"node":"other","id":3},{"node":"west","id":4}]' ;;
    3) print -r -- '[{"node":"blue-91"},{"node":"blue-91"},{"node":"green-84"}]' ;;
  esac
}
function docker { [[ $1 == ps ]] && print -l NAMES delete api-1 api-1 worker-2; }
function inspect_line { zle -M "buffer=<$BUFFER> ghost=<$POSTDISPLAY>"; }
zle -N inspect_line
bindkey '^X^B' inspect_line
function inspect_more { _as_more; inspect_line; }
zle -N _as_more inspect_more
# Observe a completed response without sleeping or pressing a key to reveal it.
function inspect_output_choices {
  _as_read "$@"
  if [[ $BUFFER == (docker|fleet|python)' '* && $#_AS_LINES -gt 0 ]]; then inspect_line; fi
}
zle -N .lmsuggest-read inspect_output_choices
function ssh { print -r -- 'NAME'; print -r -- 'remote-only'; return 255; }
''')
    dbfile = state/'history.sqlite3'
    def rows():
        with sqlite3.connect(dbfile) as db:
            return list(db.execute('select line,status from history order by rowid'))
    try:
        shell = Shell(env, root)
        warning = b'lmsuggest: disable zsh-autosuggestions'
        assert warning not in shell.screen
        assert (root/'initializations').read_text() == 'init\n'
        # A shell loaded before the upgrade must not consume new-format results.
        for greeting in ('hello', 'hello-v3', 'hello-v4', 'hello-v11', 'hello-v12', 'hello-v14', 'hello-v15', 'hello-v16', 'hello-v17', 'hello-v18', 'hello-v19'):
            with socket.socket(socket.AF_UNIX) as old:
                old.settimeout(2)
                old.connect(str(state/'daemon.sock'))
                old.sendall(f'{greeting}\told\t\t\t\npredict\told\t1\t/\techo pre\nbye\told\n'.encode())
                try:
                    assert old.recv(1024) == b''
                except ConnectionResetError:
                    pass
        cli(env, 'stop')
        cli(env, 'start')
        shell.run('true')
        shell.type(b'echo pre')
        shell.wait_for(b'existing argument')
        shell.type(b'\x1b[1;5C')
        shell.wait_for(b'argument')
        shell.type(b'\x1b[C\r')
        shell.wait_for(b'AS> ')
        measure_suggestion(shell, '--latency' in sys.argv)
        shell.type(b'\x1b[C\r')
        shell.wait_for(b'AS> ')
        check_ties(shell)
        check_transfer(shell)
        check_recovery(shell)
        shell.run('ssh -p 2222 -l alice staging uptime')
        shell.type(b'ssh-copy-id -p ')
        shell.wait_for(b'2222 alice@staging')
        inspect(shell, b'buffer=<ssh-copy-id -p > ghost=<2222 alice@staging>')
        shell.run('\x15')
        shell.run('ssh user@staging')
        shell.type(b'ssh-copy-id ')
        screen = shell.wait_for(b'user@staging')
        assert b'remote-only' not in screen
        shell.type(b'\x15\r')
        shell.wait_for(b'AS> ')
        for value in ('visible', 'hidden', 'hidden'):
            shell.run('echo scoped-' + value)
        restricted = Shell(dict(env, HISTORY_IGNORE='echo scoped-hidden'), root)
        try:
            restricted.type(b'echo scoped-')
            restricted.wait_for(b'visible')
            restricted.type(b'\x18\x0e')
            time.sleep(.05)
            inspect(restricted, b'buffer=<echo scoped-> ghost=<visible>')
            why = restricted.run('\x15lmsuggest why')
            assert b'#1 ' in why and b'#2 ' not in why, why
            restricted.type(b'echo scoped-')
            restricted.wait_for(b'visible')
            restricted.type(b'\x1b[C')
            restricted.wait_for(b'visible')
            inspect(restricted, b'buffer=<echo scoped-visible> ghost=<>')
            restricted.run("\x15LMSUGGEST_PRIVATE_COMMANDS='\"echo\"'")
            check_excluded(restricted, b'ech')
            shell.type(b'echo scoped-')
            shell.wait_for(b'hidden')
            shell.run('\x15')
        finally:
            restricted.close()
        shell.run(' echo leading-space-data')
        shell.run('HISTORY_IGNORE=\"echo excluded*\"')
        shell.run('echo excluded-history-line')
        shell.run('print normal-tab-completion > tab-completion-test')
        shell.type(b'cat tab-co\t\r')
        shell.wait_for(b'normal-tab-completion')
        shell.wait_for(b'AS> ')
        shell.run('lmsuggest-pause')
        shell.run('echo paused-only-phrase')
        shell.run('lmsuggest-resume')
        shell.run('false')
        shell.close()
        assert b'paused-only-phrase' in (root/'history').read_bytes()
        captured = rows()
        assert ('false', 1) in captured and ('ssh user@staging', 255) in captured, captured
        assert ('inventory show worker-8fb9', 0) in captured, captured
        assert [line for line, _ in captured if line.startswith('docker ')] == ['docker ps'], captured
        assert ('echo preexisting argument', 0) in captured, captured
        assert ('echo excluded-history-line', 0) not in captured, captured
        assert b'No displays' in cli(env, 'stats').stdout
        check_forget_reply(env, root)
        check_coverage(env, root)
        check_stats(env, root/'metrics')
        check_refresh(env, root/'refresh')
        check_patterns(env, root/'patterns')
        check_why(env, root/'explanations')
        check_tmux(env, root/'native')
        cli(env, 'stop')
        plain = dict(env, LMSUGGEST_NO_PTY='1')
        # An existing redraw hook must still run when lmsuggest joins it.
        with (root/'.zshrc').open('a') as rc:
            rc.write('''
function _zsh_autosuggest_start { :; }
precmd_functions+=(_zsh_autosuggest_start)
function track_redraw { [[ $BUFFER != 'echo paused-' ]] || print seen > $HOME/redrawn; }
zle -N zle-line-pre-redraw track_redraw
''')
        shell = Shell(plain, root)
        assert shell.screen.count(warning) == 1
        shell.type(b'echo paused-')
        # Check the widget as well as the database below.
        shell.type(b'\x18\x05')
        shell.wait_for(b'No suggestion')
        assert (root/'redrawn').read_text() == 'seen\n'
        shell.type(b'\x15echo after-restart\r')
        shell.wait_for(b'AS> ')
        shell.close()
        captured = rows()
        assert ('echo after-restart', 0) in captured, captured
        assert all('paused-only' not in line and 'leading-space' not in line for line,_ in captured), captured
        assert (root/'initializations').read_text().count('init') == 3
        cli(env, 'clear')
        cli(env, 'stop')
        with (root/'.zshrc').open('a') as rc:
            rc.write('typeset -g _ZSH_AUTOSUGGEST_DISABLED\n')
        shell = Shell(plain, root)
        assert warning not in shell.screen
        shell.run('echo after-clear')
        cli(env, 'stop')
        assert b'works' in shell.run('echo works')
        shell.close()
        assert not any('preexisting' in line for line,_ in rows())
        # A wrapper setup error must still yield an interactive, usable shell.
        startup = (root/'.zshrc').read_text()
        (root/'.zshrc').write_text('hash zsh=/nonexistent/lmsuggest-test-zsh\n'+startup)
        shell = Shell(env,root)
        shell.run('true')
        shell.close()
        assert (root/'initializations').read_text().count('init') == 5
        
        (root/'.zshrc').write_text(startup)
        check_import(env, root)
        check_doctor(env, root)
        # Multiplexers derive automatic titles from the outer PTY's foreground job.
        for mux in ({'TMUX': '/tmp/tmux-test,1,0'}, {'HERDR_ENV': '1'},
                    {'HC_TERMINAL_ID': 't1', 'HC_TERMINAL_SOCKET': str(root/'missing.sock'),
                     'TERM_PROGRAM': 'ghostty'},
                    {'TERM': 'xterm-kitty'}, {'TERM_PROGRAM': 'WezTerm'}):
            shell = Shell(dict(env, **mux), root)
            try:
                assert os.tcgetpgrp(shell.fd) == shell.pid, mux
                shell.run('cd ..')
                foreground = Path(f'/proc/{os.tcgetpgrp(shell.fd)}')
                assert (foreground/'cwd').resolve() == root.parent, mux
                shell.run('echo mux-history')
                shell.type(b'echo mux-')
                shell.wait_for(b'history')
            finally:
                shell.close()
        shell = Shell(dict(env, TMUX='/tmp/tmux-test,1,0', LMSUGGEST_NO_PTY='0', LMSUGGEST_LOOKAHEAD='1'), root)
        try:
            measure_suggestion(shell, '--latency' in sys.argv)
        finally:
            shell.close()
        check_lookahead(env, root)
        check_work(env, root)
        check_clear_during_execution(env, root)
        check_branches(env, root)
        check_paths(env, root)
        check_adapter(env, root)
        check_preferences(env, root)
        check_private(env, root)
        check_command_names(env, root)
        check_refill(env, root)
        print('Zsh PTY, output, SSH, word/full accept, pause/restart, clear, fallback and multiplexer titles: PASS')
    finally:
        if (state/'daemon.sock').exists():
            cli(env, 'stop')


if __name__ == '__main__':
    with tempfile.TemporaryDirectory() as directory:
        main(Path(directory))
