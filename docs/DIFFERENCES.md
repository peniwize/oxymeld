# Differences from Meld 3.24.1

Everything else is meant to be the same; please treat other differences as mistakes.  "Original" is the Python version.

## Problems of the original that are solved

Performance
* Changes in long files are shown before GTK has measured all lines (100,000 lines: 0.8 s instead of 23 s), and the
  position in the text is kept meanwhile.
* Folders are scanned in threads and need less memory (100,000 equal files: 2.5 s instead of 77 s).
* Memory of closed comparisons is freed.

File comparison
* Gutters, link maps and the overview are redrawn when a message moves the text or line heights change.
* Changes that the user makes while a comparison runs in the background are compared again.
* Lines are found correctly in texts with mixed line ends; patches are split only at real line ends.
* A comparison that is loaded in a hidden tab does not take the keyboard focus from the shown one, and shows the
  position of the cursor in its status bar.
* Without a focused pane, actions do nothing instead of changing the last pane.  "Remove synchronisation point" does
  nothing if there is none at the cursor, instead of removing the last one.
* Names with `&` or `<` are shown correctly in messages, labels and dialogs.
* Special files that cannot be read show a message.
* The background of gutters follows a change of the theme.

Folder comparison
* A file that changed, but has the same size and time as before, is compared again when refreshing.
* A name filter that matches a line break does not stop the scan; files dated 1970 are not taken for missing ones.
* Copying a folder into itself is refused, copying a link never changes the file it points to, and errors when a
  file is closed are reported.  A failed copy is followed by a new scan.
* What will be deleted is determined before the question is shown.
* Buttons and emblems are up to date after changes, and copying works again after a scan was stopped.

Version control
* Darcs and CVS are found with their current versions.
* Adding and committing with Bazaar works, and its unversioned files are not shown as normal ones.
  The state of symbolic links is shown, and deleted ones have their real names.
* Files deleted from a Darcs repository are shown.  In a subfolder, states belong to the right files.
* Updating a part of the tree also forgets old states, works if the command ran in a folder above the shown one,
  and updates the row of the folder itself.
* A single file that git does not know keeps its state when it is refreshed.
* Files are found by their whole name (not "ab" in a folder "a"), and names that start with "-" are not taken for
  options.
* Names that are not ASCII, and files in subfolders, are correct in the list of files to commit.
* Refreshing waits for running commands instead of ending them.  Commands are ended when their tab is closed.
* Actions that a system does not have are disabled, such as "push" with Mercurial.
* Errors are shown in the console; a view of a subfolder is updated after commands.

Application
* `meld` starts with file names that are not UTF-8, and with addresses of unknown kinds (it shows a message; the original
  hangs without a window).
* An invalid command for the external editor shows a message.  Files that are not local are opened with the default
  program.
* Invalid name filters such as `[]` are marked in the preferences.

## Other differences

* While files are copied, scans wait.  Fewer steps are shown as text in the status bar.
* Python's nested formats, `!a` and formats for numbers are errors in the command for the external editor.

## Kept from the original

These look like mistakes, but are part of its behaviour:
* The emblem for symbolic links never appears.
* Copying a folder stops if something else exists where a link has to be made.
* "Next change" looks only at the first pane in folders.
* With "ignore case", a copied file gets the spelling of the source.
* The sides of conflicts in Subversion.

## How equality was tested

Most tests compare with the unchanged original.  For version control, `crates/meld/tests/vcview.py` first corrects
the mistakes listed above in the original (function `correct_original`) and then compares, so for these cases it shows
that both behave as intended, not that the unchanged original does the same.
