"""Offline only. Fit on authorized training events; emit no text examples."""
from collections import Counter
import hashlib
import json
import math
import sys
from time import perf_counter_ns
import torch
from transformers import AutoModelForCausalLM, AutoTokenizer


torch.set_num_threads(1)
seed, epochs, rank_size = 0, 3, 2
torch.manual_seed(seed)
base = sys.argv[1]
tokenizer = AutoTokenizer.from_pretrained(base, local_files_only=True, trust_remote_code=False)
model = AutoModelForCausalLM.from_pretrained(base, local_files_only=True, trust_remote_code=False,
                                             use_safetensors=True, torch_dtype=torch.float32)
model.eval().requires_grad_(False)
head = model.get_output_embeddings()
if not isinstance(head, torch.nn.Linear):
    raise ValueError('incompatible output projection')
# Only A and B are trainable. Keep even tied input/output embeddings frozen.
a = torch.randn(rank_size, head.in_features) / head.in_features ** .5
b = torch.zeros(head.out_features, rank_size)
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
frequency = Counter()
for epoch in range(epochs):
    for row in rows:
        sample = example(*row)
        if sample is None:
            continue
        if trials is not None and epoch == 0:
            frequency[row[1]] += 1
        h, base_logits, target = sample
        loss = torch.nn.functional.cross_entropy(base_logits + (h @ a.T) @ b.T, target)
        optimizer.zero_grad()
        loss.backward()
        optimizer.step()


def score(h, logits, target, adapted):
    if adapted:
        logits = logits + (h @ a.T) @ b.T
    value = -torch.nn.functional.cross_entropy(logits, target).item()
    if not math.isfinite(value):
        raise ValueError('non-finite score')
    return value


# Compile the lookup only from training rows. Held-out candidates never enter it.
scores = {}
with torch.no_grad():
    for prefix, suffix in dict.fromkeys(map(tuple, rows)):
        sample = example(prefix, suffix)
        if sample is None:
            continue
        key = hashlib.sha256((prefix + suffix).encode()).hexdigest()
        scores[key] = [score(*sample, adapted) for adapted in (False, True)]
if not scores:
    if trials is not None:
        json.dump([{}, [], ''], sys.stdout)
        sys.exit()
    raise ValueError('no trainable continuations')
if trials is None:
    json.dump([a.tolist(), b.tolist(), scores], sys.stdout, allow_nan=False)
    sys.exit()


@torch.no_grad()
def rank(prefix, suffixes):
    # Charge each policy for its own path, including shared forward passes.
    times = [0, 0, 0]
    best = [float('-inf')] * 3
    picks = [0, 0, 0]
    for i, suffix in enumerate(suffixes):
        start = perf_counter_ns()
        sample = example(prefix, suffix)
        if sample is None:
            return None
        shared = perf_counter_ns() - start
        start = perf_counter_ns()
        base_score = score(*sample, adapted=False)
        base_ns = perf_counter_ns() - start
        start = perf_counter_ns()
        adapted = score(*sample, adapted=True)
        adapted_ns = perf_counter_ns() - start
        # Divide sequence likelihood by the add-one suffix frequency before
        # length normalization. Never update counts on replay.
        adjusted = adapted - math.log1p(frequency[suffix]) / sample[2].numel()
        adjusted_ns = perf_counter_ns() - start
        for k, (value, ns) in enumerate(((base_score, base_ns), (adapted, adapted_ns), (adjusted, adjusted_ns))):
            start = perf_counter_ns()
            if value > best[k]:
                best[k], picks[k] = value, i
            times[k] += shared + ns + perf_counter_ns() - start
    return picks, times


settings = (f'rank={rank_size} epochs={epochs} optimizer={type(optimizer).__name__} '
            f'lr={optimizer.param_groups[0]["lr"]} seed={seed} adjustment=add-one-train-suffix')
json.dump([scores, [rank(*trial) for trial in trials], settings], sys.stdout, allow_nan=False)
