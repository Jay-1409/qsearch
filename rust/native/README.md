# Bundled OCR libraries

The build statically links these upstream libraries. Their licenses are in the source archives.

- [Tesseract 5.5.1](https://github.com/tesseract-ocr/tesseract/releases/tag/5.5.1)
- [Leptonica 1.85.0](https://github.com/DanBloomberg/leptonica/releases/tag/1.85.0), with unused example programs and sample images omitted from the archive
- [LibTIFF 4.7.2](https://libtiff.gitlab.io/libtiff/releases/v4.7.2.html)
- [libpng 1.6.59](https://github.com/pnggroup/libpng/releases/tag/v1.6.59)
- [libjpeg-turbo 3.2.1](https://github.com/libjpeg-turbo/libjpeg-turbo/releases/tag/3.2.1)
- [zlib 1.3.2](https://github.com/madler/zlib/releases/tag/v1.3.2)

The [English model](../assets/eng.traineddata.gz) is the exact `4.0.0_best_int` model from the legacy app's pinned `@tesseract.js-data/eng@1.0.0` package. Its SHA-256 is `45b4cb346724ac1774f1c36f42f182b887bcdb28ebe63e6fff90ac41f3fcff91`. See the [model license](../assets/tessdata-LICENSE).
