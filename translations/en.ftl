# Verso's interface text in English, the source for every translation.
# How to translate: https://projectfluent.org/fluent/guide/

# This language's name in itself, shown in the list of languages.
language-name = English

## Shared words, used only where the word and its role are the same.

# Button: closes a dialog or sheet without doing anything.
common-cancel = Cancel
# Button: ends a task or an edit.
common-done = Done
# Button: closes a sheet or screen.
common-close = Close
# Button: goes to the previous page or screen.
common-back = Back
# Button: goes to the next page of a sequence.
common-next = Next
# Button: goes on with a task.
common-continue = Continue
# Button: leaves out a step.
common-skip = Skip
# Button: acknowledges a message.
common-ok = OK
# Button: keeps what was entered.
common-save = Save
# Button: deletes something for good.
common-delete = Delete
# Button: takes something off a list, keeping the thing itself.
common-remove = Remove
# Button: gives something a new name.
common-rename = Rename
# Button: tries a failed action again.
common-try-again = Try again
# Button or key: starts a search.
common-search = Search
# A setting's state, as a choice or a summary.
common-on = On
common-off = Off

## The toolkit's own text (crates/verso/src/ui).

# The battery level in a top bar and the battery indicator; short.
ui-battery = { $percent }%
# The battery level in a top bar while it charges; short.
ui-battery-charging = { $percent }% · Charging
# A page counter under a list: "2 of 7". $pages is "…" while they're still being counted.
ui-pager-of = { $page } of { $pages }
# The on-screen keyboard's key back to letters from numbers and symbols; about 3 characters.
ui-keyboard-letters = ABC
# The note beside the rotation picker's arrows.
ui-rotation-hint = Tap the side that should be the top.
# The switch beside the rotation picker on devices with a motion sensor.
ui-rotation-auto = Auto-rotate
