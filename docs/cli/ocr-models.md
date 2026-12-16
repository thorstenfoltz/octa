# --download-ocr-models

Downloads the two text recognition models (about 12 MB) that read scanned
PDF pages and pictures, into the `cache/ocr` folder next to Octa's settings.
Needs no file.

```bash
octa --download-ocr-models
```

Each file is checked against its pinned SHA-256 before it is kept, and a
download that fails leaves nothing behind. When the models are already
there and load, nothing is downloaded. The exit code is `1` when no
address had them.

After that, every action reads scanned PDFs and pictures (PNG, JPEG, WebP,
TIFF), and so does the MCP server's `read_table`:

```bash
octa --head scan.pdf
octa --convert price-list.png price-list.csv
```

Without the models those reads stop with an error that names this flag.

## Where they go

`<settings folder>/cache/ocr/`. `OCTA_CONFIG_DIR` moves the settings folder, and
the models with it. `OCTA_OCR_BASE_URL` fetches them from a mirror of
your own; the file names `text-detection.onnx` and `text-recognition.onnx`
are appended.

## Credit

[Ocrs models](https://github.com/robertknight/ocrs-models), trained on the
HierText dataset by Google Research. Licensed under CC BY-SA 4.0.

## See also

- In the app: [Text recognition](../usage/text-recognition.md)
- [Docker / Podman](docker.md#text-recognition)
