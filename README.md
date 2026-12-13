# QSearch

QSearch indexes words found inside local images and opens a browser where you can search them. The JavaScript app runs on Node.js and uses an English OCR model installed with its npm dependencies. Images stay on your computer.

## Run it

Install Node.js 22.13 or newer, then run these commands from the project directory. Replace the example folder with your image folder.

```sh
npm ci
npm start -- "/path/to/images"
```

QSearch opens [http://127.0.0.1:4040/](http://127.0.0.1:4040/). Type your search terms and press Enter or click **Search**. Click a result to open the original in a new tab. Search matches whole words regardless of case. With multiple words, the image must contain each word. Use **Load more** to see the next page.

You can search committed results while indexing runs. Restart with the same folder and index location to pick up new and changed images, retry failures, and remove deleted entries after a complete scan. Changes made while the app is running are picked up on the next scan. Keep the `.qsearch` directory to reuse OCR results.

Run `npm start -- --help` for worker count, resolution, index location, and port options. Use `--no-open` to open the printed URL manually, or `--index-only` for a scan that exits when it finishes. The index-only command reports failures through its exit code as well as the scan summary.

## Implementation outline

1. **Discover images.** Walk folders recursively and stream paths to a bounded pool. Match JPEG, PNG, WebP, AVIF, GIF, and TIFF extensions. Skip videos and symlinks. Compare file size and timestamps to skip unchanged images.
2. **Extract text in parallel.** Use Sharp to apply image orientation and bound OCR input size. Reuse Tesseract.js workers with sparse text detection for images such as street scenes and photos of clothing. [Sharp input formats](https://sharp.pixelplumbing.com/api-constructor/) · [Tesseract.js performance guide](https://github.com/naptha/tesseract.js/blob/master/docs/performance.md)
3. **Persist resumable batches.** Store each image’s relative path, file stamp, and recognized text in a local SQLite database. Commit batches as the scan proceeds. FTS5 indexes the text for whole-word search while WAL allows the browser to read during the scan. Keep the index on a local disk. [SQLite FTS5](https://www.sqlite.org/fts5.html)
4. **Serve paginated matches.** Return excerpts and lazy-load previews from the originals. This keeps browser requests small and avoids writing a second library of thumbnails to disk.
5. **Tune on representative images.** Measure image throughput, peak memory, time to first searchable result, and recognition recall. If OCR recall is low for text on T-shirts or signs, test a higher `--max-edge` and compare it with a detector-plus-cropped-OCR pipeline. If CPU is the bottleneck, compare the Node baseline with a native or GPU-backed OCR engine on the same sample before changing the architecture.

## Benchmark your collection

Start with a few hundred representative images across formats, sizes, and lighting conditions. Use a fresh data directory for each cold-index run so earlier OCR output is never reused in the comparison. The command prints the processed count and elapsed time.

```sh
npm start -- "/path/to/sample" --index-only --workers 1 --data-dir .qsearch/bench-1
npm start -- "/path/to/sample" --index-only --workers 4 --data-dir .qsearch/bench-4
```

Repeat with the same data directory to measure an unchanged rescan. Estimate first-pass runtime by dividing the total **image count** by the measured images per second. Compare OCR accuracy against a manually checked set of words, including small or angled lettering, before choosing a resolution for the full library. Changing `--max-edge` causes images to be reprocessed for the new resolution.

The current model is English, and animated or multipage images use their first frame or page. An image above 64 million pixels is reported as a scan failure. Very small, curved, or low-contrast text can be missed, especially at the default 2,200-pixel OCR cap. HEIC and camera RAW files are outside the supported format list.

Run `npm test` to verify real OCR, the search and image handlers, and incremental updates.
