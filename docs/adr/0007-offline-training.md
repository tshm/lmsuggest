# Allow offline experiments, not automatic retraining

ADR 0003's no-retraining rule remains the default. Beyond the PoC, allow three separate experiments because ordinary ranking cannot establish whether a trained model saves keystrokes. This decision enables none of them; ADRs 0001–0006 otherwise stand, including local inference, session isolation, capture exclusions, stable ghost text and separate prediction history.

## Evidence and consent

- Distributors may train locally on independently checked synthetic teacher examples only. Only synthetic-only models passing the release gates below may ship. Never execute generated commands or collect terminal records. Do not send personal working context, examples, statistics or derivatives (including weights) off-device.
- Personal LoRA requires explicit consent **before collection**, separate from statistics, inference and activation. Only a successful, independently typed execution such as `git status` qualifies. Imported history, unknown origin, accepting `git status` unchanged or editing it to `git status -s` do not.
- Preference learning requires its own prospective consent. A successful execution after choosing another candidate in the same list or correcting a fully accepted suggestion can supply a comparison. Keep only comparable features, not the rejected text. Esc alone, continuing to type, accepting one word then finishing, and a lone acceptance have no counterpart. Never infer pairs from counts.
- No examples, indexes or updates from paused, private (including leading-space or secret-bearing), excluded or SSH operations. A pause stops new evidence and prediction, not previously authorized storage. Never persist raw terminal output, unexecuted input or output-derived identifiers as training data. Split permitted execution events chronologically before making prefixes and continuations; keep related fragments together. Keep validation and final evaluation separate from fitting.

## Lifecycle

Train outside the interactive path. Keep examples, indexes, evaluations and weights local and private. Revocation stops collection, disables the affected model and deletes that purpose's examples, indexes, versions (including rollback) and pending results, not independent history or separately authorized data. Full clear revokes both and removes all prediction history, statistics, learned rules, indexes and personal artifacts, not Zsh history, the import marker or shared base models. Invalidate outstanding writers before either operation. Failure or interruption discards incomplete results; restart may load only committed, authorized, compatible versions, never revive pending work.

## Release and rollback

Record source and base revisions, teacher output terms, training and conversion permissions, tokenizer/feature schema, quantization and redistribution terms for each artifact. Unknown rights block use and distribution; permission to train does not imply permission to redistribute. Fetch models only on explicit request. Re-evaluate the exact converted format on fixed unseen events against the current method. Record hardware, cold and warm timings, gains and losses; require more net saved keys, no more wrong displays, no safety or stability regression and measured added input latency below 5 ms and fast display within 30 ms. Missing evidence is not a pass. Synthetic results cannot establish real adoption.

Never auto-promote. Check base identity and format at selection and reload. Keep the last working version on failed switch, allow explicit disable and rollback to a compatible evaluated predecessor, and retain ordinary fast suggestions when inference is unavailable.
