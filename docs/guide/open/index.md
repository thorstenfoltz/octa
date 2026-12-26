# Open files

Opening files and folders, very large files, awkward files and the tabs they land in.

![Open files](../../assets/screenshots/tabs-and-sidebar.png)

Each row is one job, with where to find it in the app, on the command line
and as an MCP tool for AI agents. A dash means that surface does not offer it.

| I want to...                                | In the app                                                                 | Command line                                                               | MCP tool                                        |
|---------------------------------------------|----------------------------------------------------------------------------|----------------------------------------------------------------------------|-------------------------------------------------|
| Open files in tabs and browse a folder      | [Tabs & Folder Sidebar](../../usage/tabs-and-sidebar.md)                   | -                                                                          | -                                               |
| Tile tabs and group them                    | [Tiles & Tab Groups](../../usage/tiles-and-tab-groups.md)                  | -                                                                          | -                                               |
| Restore pinned tabs and the last session    | [Reopen last session](../../usage/tabs-and-sidebar.md#reopen-last-session) | -                                                                          | -                                               |
| Open a file bigger than memory              | [Large Files](../../usage/large-files.md)                                  | [`--sql`](../../cli/sql.md)                                                | -                                               |
| Load the rest of a partly loaded table      | [Load Whole Table](../../usage/load-whole-table.md)                        | -                                                                          | -                                               |
| Pick the right header row                   | [Header row](../../usage/header-row.md)                                    | -                                                                          | -                                               |
| Tidy column names as the file opens         | [Clean Headers on Load](../../usage/clean-headers.md)                      | -                                                                          | -                                               |
| Open a password-protected file              | [Password-protected files](../../usage/protected-files.md)                 | -                                                                          | -                                               |
| Open a file that is damaged or cut short    | [Damaged files](../../usage/damaged-files.md)                              | [`--head`](../../cli/head.md)                                              | [`read_table`](../../mcp/tools/read_table.md)   |
| Look inside a ZIP or TAR archive            | [Archive Viewer](../../usage/archive-viewer.md)                            | -                                                                          | -                                               |
| Split a sheet holding several tables        | [Several tables on one sheet](../../usage/sheet-tables.md)                 | [`--describe`](../../cli/describe.md)                                      | [`list_tables`](../../mcp/tools/list_tables.md) |
| See what Excel hides and merges             | [Hidden rows and merged cells](../../usage/hidden-and-merged-cells.md)     | [`--head`](../../cli/head.md)                                              | [`read_table`](../../mcp/tools/read_table.md)   |
| Get the tables out of a PDF                 | [Tables from PDFs](../../usage/pdf-tables.md)                              | -                                                                          | -                                               |
| Read tables in scans and pictures           | [Text recognition](../../usage/text-recognition.md)                        | [`--download-ocr-models`](../../cli/ocr-models.md)                         | [`read_table`](../../mcp/tools/read_table.md)   |
| Get the tables out of a Word or Writer file | [Tables in Word and Writer files](../../usage/word-and-writer-tables.md)   | [`--convert`](../../cli/convert.md), [`--describe`](../../cli/describe.md) | [`read_table`](../../mcp/tools/read_table.md)   |
| Read an e-invoice (XRechnung, ZUGFeRD)      | [E-invoices](../../usage/e-invoices.md)                                    | -                                                                          | [`read_table`](../../mcp/tools/read_table.md)   |
| Read a log file as a table                  | [Log files](../../usage/log-files.md)                                      | -                                                                          | -                                               |
| Open mail, calendars and contacts           | [Mail, calendar and contact files](../../usage/mail-and-calendar-files.md) | -                                                                          | [`list_tables`](../../mcp/tools/list_tables.md) |
| Read a file again after it changed          | [Refresh a Tab](../../usage/refresh-tab.md)                                | -                                                                          | -                                               |
| Watch a file grow or a table change         | [Follow file, Refresh](../../usage/refresh-tab.md#follow-a-growing-file)   | -                                                                          | -                                               |
| Let a tab remember its layout               | [Tab memory](../../usage/tab-memory.md)                                    | -                                                                          | -                                               |
| Get told when a long task is done           | [Notifications](../../usage/notifications.md)                              | -                                                                          | -                                               |

Which formats open, and how: [Supported formats](../../getting-started/supported-formats.md).
