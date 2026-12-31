# Differences from Meld 3.24.1

Everything else is meant to work the same way; please treat other differences as mistakes.  "Original" is the Python
version.

## Name and settings

* The program is `oxymeld`, with its own name, icon, version, "About" dialog, settings, history of messages and D-Bus name, so
  that it can be used beside Meld.  At the first start the settings of Meld are copied.  Stored comparisons
  (`.meldcmp`) have the same format, and the list of recent comparisons shows those of both.
* The program `gsettings` of older systems (seen with GLib 2.80 in Ubuntu 24.04) lists the settings of Oxymeld, but only
  gets them with the name `io.github.peniwize.Oxymeld.Keys:/io/github/peniwize/Oxymeld/`.
* Started through a link called `meld`, it uses this name in its messages, and `--version` prints
  `meld 3.24.1 (Oxymeld 1.2.0)`.

## User interface: GTK 4 instead of GTK 3

The editors look and work like those of Meld: the colours of changes, the curves between the panes, the buttons to copy
changes, the overview maps, the keys.  Around them, the widgets and design of GTK 4 and libadwaita are used:

Window and dialogs
* The appearance follows the light or dark mode of the system.  The default colour scheme changes with it; other schemes stay
  as they are chosen.
* The title of the window is that of the comparison; the original always shows the name of the program.
* Dialogs are inside of the window.  Questions are asked without stopping the rest of the program.
* Tabs are those of libadwaita, also with its keys, such as Alt+1.  Their menu has "Move tab left", "Move tab right"
  and "Close Tab".
* The keyboard shortcuts also list Ctrl+Page Up and Ctrl+Page Down.
* The lists of filters and columns in the preferences have buttons in each row, and rows can be dragged.

Editors
* The map with the text of the file draws letters as blocks, as GtkSourceView 5 does.
* The colour schemes that come with GtkSourceView 5 have small changes, such as other colours for line numbers.

Folders and version control
* Rows for files that do not exist in a pane show no size, time or permissions.
* The first pane selects the top folder after a scan.  Collapsing a folder with the cursor inside selects the folder.  After
  deleting, the cursor moves on but nothing is selected; copied files stay selected.
* The version control view, too, restores the expanded subfolders when a folder is expanded again.
* The next operation waits until the user has closed the message about an error while copying or deleting.
* "Delete" is disabled in the version control view while files are being deleted.

## Problems of the original that are solved

Performance
* Changes in long files (over 5000 lines) are shown before GTK has measured all lines (100,000 lines: 0.5 s instead of 18 s), and the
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
* It starts with file names that are not UTF-8, and with addresses of unknown kinds (it shows a message; the original
  hangs without a window).
* An invalid command for the external editor shows a message.  Files that are not local are opened with the default
  program.
* Invalid name filters such as `[]` are marked in the preferences.

## Other differences

* While files are copied, scans wait.  Fewer steps are shown as text in the status bar.
* Python's nested formats, `!a` and formats for numbers are errors in the command for the external editor.
* Opening the preferences changes no setting.  A stored value that is not among the choices is shown and kept; the
  original stores the first choice instead.
* Of animated images only the first picture is shown.

## Windows and macOS

* Settings are in the registry of Windows (`HKEY_CURRENT_USER\Software\GSettings`) and on macOS in
  `~/Library/Preferences/io.github.peniwize.Oxymeld.plist`.
* The help is read on the web.
* On Windows, `\` in the command for the external editor is a separator in paths, not an escape character, and scripts such
  as `code.cmd` are found.
* On Windows, a window does not open larger than the screen, and commands of version control cannot be asked to stop, only
  ended.
* On macOS, the keyboard shortcuts use the Command key instead of Ctrl.

## Kept from the original

These look like mistakes, but are part of its behaviour:
* The emblem for symbolic links never appears.
* Copying a folder stops if something else exists where a link has to be made.
* "Next change" looks only at the first pane in folders.
* With "ignore case", a copied file gets the spelling of the source.
* The sides of conflicts in Subversion.

## How equality was tested

Most tests compare with the unchanged original.  For version control, `crates/oxymeld/tests/vcview.py` first corrects
the mistakes listed above in the original (function `correct_original`) and then compares, so for these cases it shows
that both behave as intended, not that the unchanged original does the same.
