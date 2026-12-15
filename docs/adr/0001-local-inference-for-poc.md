# Keep working context on the terminal for the PoC

Input and execution results may contain credentials or internal hostnames, so all prediction processing for the PoC will run locally. Command output will generally be kept only in the current session's memory and will not be persisted for prediction.

## Post-PoC consideration (undecided)

Keep open the option of anonymizing working context on the terminal before calling a remote API. Before deciding whether to adopt this approach, evaluate whether anonymization still allows the same destinations and paths to be identified within the context, and whether sensitive information can be recovered or inferred from fragments of output.
