"""CPU Transformers check; creates a real tiny local causal LM, no download."""
import os
import subprocess
import tempfile
from pathlib import Path
from tokenizers import Tokenizer, models, pre_tokenizers
from transformers import GPT2Config, GPT2LMHeadModel, PreTrainedTokenizerFast
import torch
from shell import BIN, Shell, adapter_trace, cli

with tempfile.TemporaryDirectory() as directory:
    root = Path(directory)
    base = root/'base'
    torch.manual_seed(0)
    vocab = {'<unk>': 0, 'print': 1, 'legacy': 2, 'recent': 3, 'pwd': 4, 'true': 5, 'newest': 6, 'older': 7}
    tokenizer = Tokenizer(models.WordLevel(vocab, unk_token='<unk>'))
    tokenizer.pre_tokenizer = pre_tokenizers.Whitespace()
    PreTrainedTokenizerFast(tokenizer_object=tokenizer, unk_token='<unk>').save_pretrained(base)
    model = GPT2LMHeadModel(GPT2Config(vocab_size=len(vocab), n_layer=1, n_head=1, n_embd=8,
                                      n_positions=32, tie_word_embeddings=False))
    model.lm_head.weight.data.zero_()
    model.save_pretrained(base)
    env = dict(os.environ, HOME=directory, ZDOTDIR=directory, PATH=f'{BIN.parent}:{os.environ["PATH"]}',
               LMSUGGEST_HOME=str(root/'state'), LMSUGGEST_BASE=str(base), LMSUGGEST_NO_PTY='1', TERM='xterm')
    (root/'.zshenv').write_text('unsetopt GLOBAL_RCS\n')
    (root/'.zshrc').write_text('eval "$(lmsuggest init zsh)"\nPS1="AS> "\n')
    shell = Shell(env, root)
    try:
        subprocess.run([BIN, 'learn', 'lora', 'on'], env=env, check=True)
        for cmd in adapter_trace():
            shell.run(cmd)
        job = subprocess.Popen([BIN, 'eval', '--lora'], env=env, stdout=subprocess.PIPE)
        shell.type(b'print rec')
        shell.wait_for(b'ent')
        report = job.communicate(timeout=45)[0]
        assert job.returncode == 0 and b'base=causal-v2:' in report and b'not applied' in report, report
        print(report.decode())
        versions = subprocess.check_output([BIN, 'adapter', 'list'], env=env)
        assert b'active=0' in versions and b'compatible=true' in versions, versions
        if b'eligible=false' in report:
            rejected = subprocess.run([BIN, 'adapter', 'use', '1'], env=env, capture_output=True)
            assert rejected.returncode and b'ineligible' in rejected.stderr, rejected
        (base/'revision').write_text('changed')
        assert b'compatible=false' in subprocess.check_output([BIN, 'adapter', 'list'], env=env)
        cli(env, 'clear')
        assert (base/'model.safetensors').is_file()

        def unseen():
            return subprocess.run([BIN, 'eval', '--lora', '--unseen'], env=env,
                                  capture_output=True, timeout=45)

        assert b'no consent' in unseen().stderr
        subprocess.run([BIN, 'learn', 'lora', 'on'], env=env, check=True)
        assert b'insufficient typed successes' in unseen().stdout
        train = ['print legacy'] * 6 + ['print recent'] * 2 + ['true legacy'] * 5 + ['true older'] + ['pwd'] * 4
        shell.type(b'\x15')
        validation = ['print newest', 'true recent', 'print legacy', 'true older', 'pwd', 'pwd']
        test = ['true legacy', 'print newest', 'true recent', 'print recent', 'pwd', 'pwd']
        for cmd in train + validation + test:
            shell.run(cmd)
        shell.type(b'print new')
        shell.wait_for(b'est')
        result = unseen()
        assert result.returncode == 0, result
        text = result.stdout.decode()
        print(text)
        assert 'events=30 train=18' in text and 'print newest' not in text
        for group in ('known', 'unseen-value', 'unseen-combination'):
            rows = [r for r in text.splitlines() if r.startswith('test '+group+' ')]
            assert {r.split()[2] for r in rows} == {'fast', 'known-only', 'base', 'lora', 'frequency-adjusted'}, rows
            assert len({tuple(r.split()[3:6]) for r in rows}) == 1, rows
            if group != 'known':
                assert all('n=1 ' in row and 'unreachable=0' in row for row in rows), rows
                assert 'fallback=1' in next(r for r in rows if 'known-only' in r)
                assert 'gained=0 lost=0' in next(r for r in rows if ' base ' in r)
        assert 'validation unseen-value fast n=1 unreachable=1' in text
        assert 'validation unseen-value frequency-adjusted n=1 unreachable=1' in text
        assert b' lora base=' not in subprocess.check_output([BIN, 'adapter', 'list'], env=env)
        subprocess.run([BIN, 'learn', 'lora', 'off'], env=env, check=True)
        assert b'no consent' in unseen().stderr

        # Both suffixes tokenize to <unk>: identical model scores. Only the
        # training frequencies can favor the less frequent continuation.
        cli(env, 'clear')
        subprocess.run([BIN, 'learn', 'lora', 'on'], env=env, check=True)
        shell.type(b'\x15')
        for cmd in ['print common'] * 5 + ['print rare', 'pwd', 'pwd', 'print rare', 'pwd']:
            shell.run(cmd)
        shell.type(b'print ra')
        shell.wait_for(b're')
        tied = unseen()
        assert tied.returncode == 0, tied
        rows = {r.split()[2]: r for r in tied.stdout.splitlines() if r.startswith(b'test known ')}
        assert b'top1=0' in rows[b'lora'] and b'gained=1' in rows[b'frequency-adjusted'], rows
        cli(env, 'clear')
        assert b'no consent' in unseen().stderr and (base/'model.safetensors').is_file()
    finally:
        shell.close()
        cli(env, 'stop')
