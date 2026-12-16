# Text recognition

A scanned PDF page, a photo of a price list, a TIFF from the fax machine:
the table on it is a picture, not text. Octa reads such tables by
recognising their text on your computer, then finds the table the same way
it does in any PDF.

## What opens this way

- **Scanned PDF pages**: a page that holds a picture and next to no text.
  Pages with real text are read as before, so a PDF of both kinds gives
  tables from both.
- **Pictures**: PNG, JPEG, WebP and TIFF. Every page of a TIFF is read.

The tables appear in the table picker as `Page 1, table 1`, `Page 2,
table 1` and so on, and open as ordinary tabs.

## The first time

Text recognition needs two model files, about 12 MB together, downloaded
once. The first time you open a scanned PDF or a picture, Octa asks:

- **Download and recognise** downloads the models, then reads the file.
  A window shows the progress, page by page, with **Cancel**.
- **Not now** opens the file without its pictures. Octa says which pages
  were not read and asks again after a restart.
- Closing the window opens nothing.

From then on recognition runs without asking and without going online.
Nothing from your file ever leaves your computer: the download is the
models, nothing else.

The models live in the `cache/ocr` folder next to Octa's settings. **Settings ->
Online data -> Text recognition (OCR)** shows whether they are there and
their size, downloads them with **Download now** and removes them with
**Delete downloaded data**.

## What to expect

Recognition works best on clean print, scanned at 200 to 300 dpi. A page
takes a few seconds. One that lies a little askew, up to about five degrees,
is straightened first, and the ruled lines of a table do not get in the way.

- **Check the figures.** Recognition can confuse 0 and O, 1 and l, or a
  comma and a point. The tab says which pages came from pictures.
- **The English alphabet only.** The models know the letters A to Z, digits
  and common punctuation, and the euro sign. Letters like ä, é or ß come
  out without their marks (a, e, B). Names need a look afterwards.
- **No handwriting**, and no text set at an angle.
- **Columns need a gap.** Two columns closer together than a letter is high
  are read as one, as in any PDF.
- **Some PDF pictures cannot be decoded**: JBIG2 and JPEG 2000. Octa
  names the pages and the kind of picture instead of guessing.
- A picture too large to decode safely (more than 16,384 pixels on a side)
  is refused, as everywhere in Octa.

## On the command line and through MCP

The command line and the MCP server read scanned PDFs and pictures like
any file once the models are there. Without them, they refuse and say how
to get them: run [`octa --download-ocr-models`](../cli/ocr-models.md) once.
A PDF with tables on its other pages is read without its scanned ones. Which
pages were read from pictures, and which were not read, stands on stderr and
in the answer's `scanned_pages_note`.

## See also

- [Tables from PDFs](pdf-tables.md)
- [Settings: Online data](../reference/settings.md#online-data)
- [Privacy](../privacy.md)
