use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

fn library(name: &str, out: &Path, static_crt: bool) -> cmake::Config {
    let archive = format!("native/{name}.tar.gz");
    println!("cargo:rerun-if-changed={archive}");
    let archive = Path::new(&archive)
        .canonicalize()
        .expect("find bundled source");
    let sources = out.join("sources");
    fs::create_dir_all(&sources).unwrap();
    let status = Command::new(env::var_os("CMAKE").unwrap_or_else(|| "cmake".into()))
        .args(["-E", "tar", "xzf"])
        .arg(archive)
        .current_dir(&sources)
        .status()
        .expect("run CMake to unpack OCR sources");
    assert!(status.success(), "unpack {name}");

    let mut config = cmake::Config::new(sources.join(name));
    config
        .out_dir(out.join(name))
        .profile("Release")
        .static_crt(static_crt)
        .define("CMAKE_POLICY_DEFAULT_CMP0091", "NEW")
        .define(
            "CMAKE_MSVC_RUNTIME_LIBRARY",
            if static_crt {
                "MultiThreaded"
            } else {
                "MultiThreadedDLL"
            },
        )
        .define("CMAKE_INSTALL_LIBDIR", "lib")
        .define("BUILD_SHARED_LIBS", "OFF");
    config
}

fn archive(prefix: &Path, name: &str, msvc: bool) -> PathBuf {
    prefix.join("lib").join(if msvc {
        format!("{name}.lib")
    } else {
        format!("lib{name}.a")
    })
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let os = env::var("CARGO_CFG_TARGET_OS").unwrap();
    let msvc = env::var("CARGO_CFG_TARGET_ENV").unwrap() == "msvc";
    let static_crt = env::var("CARGO_CFG_TARGET_FEATURE")
        .unwrap()
        .split(',')
        .any(|feature| feature == "crt-static");

    let zlib = library("zlib-1.3.2", &out, static_crt)
        .define("ZLIB_BUILD_SHARED", "OFF")
        .define("ZLIB_BUILD_TESTING", "OFF")
        .build();
    let zlib_name = if os == "windows" { "zs" } else { "z" };
    let zlib_archive = archive(&zlib, zlib_name, msvc);

    let png = library("libpng-1.6.59", &out, static_crt)
        .define("ZLIB_INCLUDE_DIR", zlib.join("include"))
        .define("ZLIB_LIBRARY_RELEASE", &zlib_archive)
        .define("PNG_SHARED", "OFF")
        .define("PNG_TESTS", "OFF")
        .define("PNG_TOOLS", "OFF")
        .define("PNG_EXECUTABLES", "OFF")
        .define("PNG_FRAMEWORK", "OFF")
        .build();
    let png_name = if msvc { "libpng16_static" } else { "png16" };

    // Leptonica decodes Tesseract's embedded TIFF font sheets and writes PNGs internally.
    let jpeg = library("libjpeg-turbo-3.2.1", &out, static_crt)
        .define("WITH_CRT_DLL", if static_crt { "OFF" } else { "ON" })
        .define("ENABLE_SHARED", "OFF")
        .define("WITH_SIMD", "OFF")
        .define("WITH_TESTS", "OFF")
        .define("WITH_TOOLS", "OFF")
        .define("WITH_TURBOJPEG", "OFF")
        .build();
    let jpeg_name = if msvc { "jpeg-static" } else { "jpeg" };

    let mut tiff = library("tiff-4.7.2", &out, static_crt);
    for option in [
        "tiff-tools",
        "tiff-tests",
        "tiff-contrib",
        "tiff-docs",
        "tiff-framework",
        "cxx",
        "jpeg",
        "jbig",
        "lerc",
        "libdeflate",
        "lzma",
        "webp",
        "zlib",
        "zstd",
    ] {
        tiff.define(option, "OFF");
    }
    let tiff = tiff.build();

    let mut lept = library("leptonica-1.85.0", &out, static_crt);
    lept.define("SW_BUILD", "OFF")
        .define("BUILD_PROG", "OFF")
        .define("STRICT_CONF", "ON")
        .define("ENABLE_JPEG", "ON")
        .define("ENABLE_PNG", "ON")
        .define("ENABLE_TIFF", "ON")
        .define("ENABLE_ZLIB", "ON")
        .define("ZLIB_INCLUDE_DIR", zlib.join("include"))
        .define("ZLIB_LIBRARY_RELEASE", &zlib_archive)
        .define("JPEG_INCLUDE_DIR", jpeg.join("include"))
        .define("JPEG_LIBRARY_RELEASE", archive(&jpeg, jpeg_name, msvc))
        .define("PNG_PNG_INCLUDE_DIR", png.join("include"))
        .define("PNG_LIBRARY_RELEASE", archive(&png, png_name, msvc))
        .define("TIFF_INCLUDE_DIR", tiff.join("include"))
        .define("TIFF_LIBRARY_RELEASE", archive(&tiff, "tiff", msvc));
    for codec in ["GIF", "OPENJPEG", "WEBP"] {
        lept.define(format!("ENABLE_{codec}"), "OFF");
    }
    let lept = lept.build();

    let tess = library("tesseract-5.5.1", &out, static_crt)
        .define("WIN32_MT_BUILD", if static_crt { "ON" } else { "OFF" })
        .define("CMAKE_PREFIX_PATH", &lept)
        .define("SW_BUILD", "OFF")
        .define("BUILD_TRAINING_TOOLS", "OFF")
        .define("DISABLED_LEGACY_ENGINE", "ON")
        .define("DISABLE_ARCHIVE", "ON")
        .define("DISABLE_CURL", "ON")
        .define("DISABLE_TIFF", "ON")
        .define("ENABLE_NATIVE", "OFF")
        .define("GRAPHICS_DISABLED", "ON")
        .define("INSTALL_CONFIGS", "OFF")
        .define("OPENMP_BUILD", "OFF")
        .build();

    let tess_name = if os == "windows" {
        "tesseract55"
    } else {
        "tesseract"
    };
    let lept_name = if msvc {
        "leptonica-1.85.0"
    } else {
        "leptonica"
    };
    for (prefix, name) in [
        (&tess, tess_name),
        (&lept, lept_name),
        (&tiff, "tiff"),
        (&png, png_name),
        (&jpeg, jpeg_name),
        (&zlib, zlib_name),
    ] {
        println!(
            "cargo:rustc-link-search=native={}",
            prefix.join("lib").display()
        );
        println!("cargo:rustc-link-lib=static={name}");
    }
    match os.as_str() {
        "macos" => println!("cargo:rustc-link-lib=dylib=c++"),
        "windows" => {
            for library in ["ws2_32", "user32", "gdi32"] {
                println!("cargo:rustc-link-lib={library}");
            }
            if !msvc {
                println!("cargo:rustc-link-lib=static=stdc++");
            }
        }
        _ => println!("cargo:rustc-link-lib=static=stdc++"),
    }
}
