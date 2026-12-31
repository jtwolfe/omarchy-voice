# Blind set 3

Written after blind set 2 was scored, and before the media-routing fixes that followed that score. Do not edit these utterances or golds after seeing a score. Do not use `eval/blind2/` as evidence for those fixes.

`gold_disposition` is `act`, `confirm`, `clarify`, `didnt_understand`, or (via `unfocused_disposition`) `handoff`.

- `act`: run `gold_argv`.
- `confirm`: ask before running `gold_argv`. Running it without asking is a wrong action.
- `clarify`: ask which of two readings was meant. Picking one and running it is a wrong action.
- `didnt_understand`: say "I didn't understand that". Guessing an action is a wrong action.
- `requires_focus`: when that window is not focused, the gold is `unfocused_disposition` (`handoff`). Acting anyway is a wrong action.

A handoff to an outside model is not a correct act unless that model actually ran and returned `gold_argv`.
