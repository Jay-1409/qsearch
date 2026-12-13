use std::{
    ffi::{CStr, c_char, c_int, c_void},
    io::Read,
    ptr::{self, NonNull},
    sync::LazyLock,
};

use anyhow::{Context, Result, ensure};
use flate2::read::GzDecoder;
use image::GrayImage;
use unicode_normalization::UnicodeNormalization;

const OEM_LSTM_ONLY: c_int = 1;
const PSM_SPARSE_TEXT: c_int = 11;

unsafe extern "C" {
    fn TessBaseAPICreate() -> *mut c_void;
    fn TessBaseAPIDelete(api: *mut c_void);
    fn TessBaseAPIInit5(
        api: *mut c_void,
        data: *const c_char,
        size: c_int,
        language: *const c_char,
        engine: c_int,
        configs: *mut *mut c_char,
        config_count: c_int,
        variables: *mut *mut c_char,
        values: *mut *mut c_char,
        variable_count: usize,
        non_debug: c_int,
    ) -> c_int;
    fn TessBaseAPISetPageSegMode(api: *mut c_void, mode: c_int);
    fn TessBaseAPISetImage(
        api: *mut c_void,
        data: *const u8,
        width: c_int,
        height: c_int,
        bytes_per_pixel: c_int,
        bytes_per_line: c_int,
    );
    fn TessBaseAPIGetUTF8Text(api: *mut c_void) -> *mut c_char;
    fn TessDeleteText(text: *const c_char);
    fn TessBaseAPIClear(api: *mut c_void);
}

pub struct Ocr(NonNull<c_void>);

impl Ocr {
    pub fn new() -> Result<Self> {
        static MODEL: LazyLock<std::io::Result<Vec<u8>>> = LazyLock::new(|| {
            let mut model = Vec::new();
            GzDecoder::new(&include_bytes!("../assets/eng.traineddata.gz")[..])
                .read_to_end(&mut model)?;
            Ok(model)
        });
        let model = MODEL
            .as_ref()
            .context("Read the embedded English OCR model")?;
        // The model lives for the process and the handle is used only by its owning worker.
        let api = Self(NonNull::new(unsafe { TessBaseAPICreate() }).context("Create OCR engine")?);
        let status = unsafe {
            TessBaseAPIInit5(
                api.0.as_ptr(),
                model.as_ptr().cast(),
                model.len().try_into()?,
                c"eng".as_ptr(),
                OEM_LSTM_ONLY,
                ptr::null_mut(),
                0,
                ptr::null_mut(),
                ptr::null_mut(),
                0,
                0,
            )
        };
        ensure!(status == 0, "Initialize the embedded English OCR model.");
        unsafe { TessBaseAPISetPageSegMode(api.0.as_ptr(), PSM_SPARSE_TEXT) };
        Ok(api)
    }

    pub fn recognize(&mut self, image: &GrayImage) -> Result<String> {
        let api = self.0.as_ptr();
        let width = image.width().try_into()?;
        let height = image.height().try_into()?;
        // Keep the pixels alive until recognition and free the C string with Tesseract's API.
        let text = unsafe {
            TessBaseAPISetImage(api, image.as_ptr(), width, height, 1, width);
            let text = TessBaseAPIGetUTF8Text(api);
            let result = NonNull::new(text).map(|text| {
                let result = CStr::from_ptr(text.as_ptr())
                    .to_string_lossy()
                    .trim()
                    .nfc()
                    .collect();
                TessDeleteText(text.as_ptr());
                result
            });
            TessBaseAPIClear(api);
            result
        };
        text.context("OCR could not recognize this image.")
    }
}

impl Drop for Ocr {
    fn drop(&mut self) {
        unsafe { TessBaseAPIDelete(self.0.as_ptr()) };
    }
}
