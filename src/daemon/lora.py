"""Offline only. Fit on authorized training events; emit no text examples."""
import hashlib
import json
import math
import sys
from time import perf_counter_ns
import torch
from transformers import AutoModelForCausalLM, AutoTokenizer


torch.set_num_threads(1)
torch.manual_seed(0)
base = sys.argv[1]
tokenizer = AutoTokenizer.from_pretrained(base, local_files_only=True, trust_remote_code=False)
model = AutoModelForCausalLM.from_pretrained(base, local_files_only=True, trust_remote_code=False,
                                             use_safetensors=True, torch_dtype=torch.float32)
model.eval().requires_grad_(False)
head = model.get_output_embeddings()
if not isinstance(head, torch.nn.Linear):
    raise ValueError('incompatible output projection')
# Only A and B are trainable. Keep even tied input/output embeddings frozen.
a = torch.randn(2, head.in_features) / head.in_features ** .5
b = torch.zeros(head.out_features, 2)
optimizer = torch.optim.AdamW([a.requires_grad_(), b.requires_grad_()], lr=.025)


def example(prefix, suffix):
    left = tokenizer.encode(prefix, add_special_tokens=False)
    right = tokenizer.encode(suffix, add_special_tokens=False)
    if not left or not right or len(left) + len(right) > min(128, model.config.max_position_embeddings):
        return None
    ids = torch.tensor(left + right)
    # Capture actual input to the frozen LM head, including any final normalization.
    hidden = []
    handle = head.register_forward_pre_hook(lambda _module, args: hidden.append(args[0]))
    with torch.no_grad():
        logits = model(ids[:-1].unsqueeze(0), use_cache=False).logits[0, len(left)-1:]
    handle.remove()
    return hidden[0][0, len(left)-1:], logits, ids[len(left):]


rows, trials = json.load(sys.stdin)
for _ in range(3):
    for row in rows:
        sample = example(*row)
        if sample is None:
            continue
        h, base_logits, target = sample
        loss = torch.nn.functional.cross_entropy(base_logits + (h @ a.T) @ b.T, target)
        optimizer.zero_grad()
        loss.backward()
        optimizer.step()

# Compile the lookup only from training rows. Held-out candidates never enter it.
scores = {}
with torch.no_grad():
    for prefix, suffix in dict.fromkeys(map(tuple, rows)):
        sample = example(prefix, suffix)
        if sample is None:
            continue
        h, logits, target = sample
        key = hashlib.sha256((prefix + suffix).encode()).hexdigest()
        scores[key] = [-torch.nn.functional.cross_entropy(z, target).item()
                       for z in (logits, logits + (h @ a.T) @ b.T)]
if not scores:
    if trials is not None:
        json.dump([{}, []], sys.stdout)
        sys.exit()
    raise ValueError('no trainable continuations')
if trials is None:
    json.dump([a.tolist(), b.tolist(), scores], sys.stdout, allow_nan=False)
    sys.exit()


@torch.no_grad()
def rank(prefix, suffixes):
    # Charge the same tokenizer and frozen forward pass to both policies.
    times = [0, 0]
    best = [float('-inf')] * 2
    picks = [0, 0]
    for i, suffix in enumerate(suffixes):
        start = perf_counter_ns()
        sample = example(prefix, suffix)
        if sample is None:
            return None
        h, logits, target = sample
        shared = perf_counter_ns() - start
        for k in range(2):
            start = perf_counter_ns()
            z = logits if not k else logits + (h @ a.T) @ b.T
            score = -torch.nn.functional.cross_entropy(z, target).item()
            if not math.isfinite(score):
                raise ValueError('non-finite score')
            if score > best[k]:
                best[k], picks[k] = score, i
            times[k] += shared + perf_counter_ns() - start
    return picks, times


json.dump([scores, [rank(*trial) for trial in trials]], sys.stdout, allow_nan=False)
