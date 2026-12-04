# Review a local Markdown plan

Open a plan with `milo plan-review rollout.md`. This is separate from `milo view` (reading and editing files) and `milo review` (reviewing a patch). Plan review needs a terminal, not a Git repository or a Rex session.

1. Move to a line with ↑/↓. For a passage, press **v** on its first line and move to the last line. Press **i** to comment. **Enter** saves the comment locally; **Esc** cancels the draft.
2. Press **p** to preview **Revise**, which quotes the selected lines alongside their comments. Press **a** to preview **Approved**, which names a snapshot without including comments. Press **c** in the preview to copy the feedback to the terminal clipboard. Nothing is sent or pasted for you. Use a terminal with clipboard copying enabled.
3. When the plan changes, press **r** to reload it, or reopen it. **d** shows changed lines, with old and new line numbers, against the last saved review of a different snapshot. **Esc** returns to the source. **n** lists saved notes and verdicts with their original snapshot IDs and quotes. A moved or deleted passage doesn't inherit a live comment, and a comment saved while the file was changing stays on the snapshot where you started it.

In Plan changes, **[** jumps to the previous change and **]** jumps to the next, without wrapping at either end. The counter and `>` marker show the current group. Each group is a run of added or removed lines separated from the next by unchanged text, even when that text is not displayed. Use **↑/↓** to read within a group, **Home** for the comparison details, and **?** for keys. Moving between changes does not edit the plan, save a verdict, or copy anything.

The preview names the exact snapshot, and Milo checks the file again before copying. A changed, replaced or unreadable file blocks the copy. Approval doesn't carry over to a new snapshot, even if the editor writes the same text again. The snapshot ID is a local label; the saved review keeps the actual source bytes as well as the notes and verdict. A copy is a statement about that snapshot, not about future edits.

Milo keeps the two most recent saved snapshots per plan under its private local state directory, for up to 16 plans. Saving your first comment or copying a verdict for another version starts a new saved snapshot. **C**, then **Enter**, clears this plan's saved snapshots, notes, and verdicts; it doesn't touch the plan or clipboard.

Plans must be regular UTF-8 `.md` or `.markdown` files, at most 128 KiB and 4,000 lines. Each snapshot holds up to 12 comments. A quote can cover up to 20 lines and 2 KiB, and a comment can hold up to 2,000 bytes.
