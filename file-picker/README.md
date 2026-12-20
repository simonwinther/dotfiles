# File and PDF picker

**Super+Z** opens one picker for PDFs and other files. It starts on your PDFs
in Vim normal mode. Cached filenames appear immediately while a background
scan refreshes the list, with the newest files first.

- **/** filters the PDF filenames. **Ctrl+J** moves down one result and
  **Ctrl+K** moves up, including while typing a filter. **Enter** opens the selected PDF.
- **Space s** searches inside PDFs. Type a phrase such as
  `non-maximum supression` to see each matching page, filename and passage.
- **Space f** narrows everything to one folder, such as a course's lecture
  directory. Type to filter the folders that contain PDFs, then press **Enter**.
  The PDF list, **Space s** content search and **Space a** file browsing then
  stay inside that folder. **Space p** jumps straight to the selected PDF's
  folder. Both also work from content results and keep the search phrase.
  **Esc** in normal mode leaves the folder and restores the previous list.
- To search any folder, not just ones with PDFs, press **Space a** then
  **Space f**. The list includes every folder that holds files, for example
  `dev/hyprspace`, and filename search starts inside it right away.
- **Space c** copies the selected PDF as a file you can paste, including from
  a content result. **Space y** copies its path as text.
- **Space a** opens **Browse all files** in the same window. Type to filter by
  name or path. Press **Enter** to copy the highlighted file, or mark several
  with **Tab** and press **Enter** to copy them together. In normal mode,
  **Space g** opens a drag card for the selection and **Space o** opens it.

## History

The picker remembers where each session went, not just which file it opened:
the folders you narrowed to, whether you browsed all files or searched PDF
contents, the queries you typed along the way, and the final action.

- **Space l** opens the history view from any view. Type to fuzzy-search past
  sessions, such as `PDFs › in uni/ml › contents “backprop” → opened week3.pdf p.12`.
  **Tab** (or **Ctrl+R**) cycles four tabs:
  - **Recent**: newest first. **Enter** rebuilds the same folders and queries
    and selects the file you chose, so a second **Enter** repeats it.
  - **Searches**: everything you searched for: PDF names, file names and PDF
    contents, each with the folder you searched in, most frequent first.
    **Enter** goes back there with the same query.
  - **Frequent**: the sessions you repeat most, with recent repeats weighing more.
  - **Routes**: the paths through folders and views you take most often,
    regardless of what you searched for. **Enter** walks the route and leaves
    you typing a new query, for example in content search inside a course folder.
- **Space .** repeats the latest session directly (PDF list and content search).
- **Esc** after a replay retraces the session's folders, just like the original.
- **Ctrl+X** in the history view forgets the highlighted entry.

A session is saved as soon as it moves into a folder or another view, again
when you pause typing for about a second, and when it ends, so closing the
window any way still records its route and searches. Refining a query updates
the search; replacing it with a different one keeps both.
Backing out with Esc keeps the deepest trail. The history view and **Space .**
skip the session you are in.

History lives in `$XDG_STATE_HOME/file-picker/history.jsonl` (normally
`~/.local/state/file-picker/history.jsonl`), readable only by you. Set
`FILE_PICKER_HISTORY` to another path, or to an empty value to turn it off.

**Space x** asks for confirmation before moving the selected files to Trash.
The dialog lists the selection; **y** confirms, while **Enter**, **n**, or **Esc**
cancels. In content results, this deletes the entire PDF, not just its page.

**Space d** opens the containing directory in your default file manager from
any view. For marked files, each containing directory opens once.

Press **Esc** to finish typing, **j/k** to preview the next or previous result,
and **Enter** to open the page in Zathura. **gg/G** jump to the first or last
result. **i** or **/** resumes editing. Spaces in insert mode are ordinary
query characters.

In normal mode, **?** opens a scrollable keyboard reference for the current
view. **Esc** or **?** closes help. In insert mode, `?` stays part of the query.
**Alt+S** shows jump labels: type a label to select that row and return to normal
mode, ready for a Space action. It works in every list: PDFs, all files, PDF
content results, the folder chooser and history. **Alt+S** or **Esc** cancels.

In normal mode, **Space** shows the current view's actions in the lower-right
corner. **Esc** dismisses the menu. From either content results or the
all-files view, **Esc** in normal mode restores the original PDF list, filter
and selection. **Esc** at the top level closes the picker.

PDF content search runs inside the Rust picker. It streams passages into
the fuzzy matcher as it reads documents and reuses the private cache in
`$XDG_CACHE_HOME/file-picker` (normally `~/.cache/file-picker`). Changed
PDFs are read again. Image-only scans need an OCR text layer.

The picker opens a disposable floating terminal on the current workspace.
A shared terminal host prepares fonts and GTK at login. Opening another
picker closes the previous window.

| Key | Action |
| --- | --- |
| Enter | Copy selected files, or open the selected PDF or page |
| Tab / Shift+Tab | Select or deselect files |
| Ctrl+D / Ctrl+U | Scroll half a page |
| Space | Show actions for the current view in normal mode |
| Ctrl+G | Open a native drag card |
| Ctrl+Y | Copy an absolute path |
| Ctrl+R | Refresh the filename list |
| Ctrl+T | Switch between newest-first and name order |
| Ctrl+A | Include dependency, build, and cache directories in file search |
| Ctrl+S | Search readable files across the computer in file search |
| Escape | Close the file picker or step back in the PDF picker |

The drag card remains available across workspaces and closes after a successful
drop. Its palette and the picker palette follow the desktop appearance.

NixOS builds the picker, SQLite support, and drag helper declaratively. Home
Manager installs the configuration and starts the shared terminal preparation
service. Rebuild the host configuration after editing the source.

To start inside a folder from a shell, run
`file-picker --pdf --root ~/path/to/lectures` (or `--root .`).

On other distributions, Stow owns the file-picker and Hyprland configuration.
The portable build launcher uses the shared Rust build helper and keeps its
source snapshot, compiler output, and executables in the local cache. Runtime
requirements include SQLite, fd, Ghostty, clipboard tools, and Zathura for PDFs.
PDF content search requires the Poppler utilities `pdftotext` and `pdftoppm`.
Ghostty and Kitty display a page image. Other terminals show the page text.
The drag helper also requires GTK 4.

Index maintenance can refresh, inspect, remove cached paths, or clear a scope.
Removing an index entry never deletes the actual file. The command help lists
the maintenance options and cache overrides.

While cached results are idle, the index feed sleeps until a cache change,
refresh completion, or the existing 30-second refresh deadline. It also stops
promptly when its output pipe closes. Kernel notifications and process handles
replace repeated SQLite checks; when those facilities are unavailable, the
feed retains bounded polling. Large refresh errors are drained and capped so
a full diagnostics pipe cannot stall the picker or consume unbounded memory.

An unsupported or corrupt index is moved with its SQLite sidecars into a private
`index.sqlite3.quarantine-*` directory beside the cache, then replaced with an
empty current index. The next refresh rebuilds cached results from the filesystem.
Recovery reports the quarantine location on stderr. If the cache is busy or
cannot be recovered, the picker can still use a live scan.
Nonempty files shorter than a SQLite header are rejected before SQLite opens
them, preserving their original sidecars for inspection.
