// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Build script embedding the Windows application icon and executable version
//! metadata on Windows targets. The Win32 application manifest (DPI awareness
//! and UTF-8 code page) is already embedded by `gpui` itself, so we avoid
//! duplicating resource `RT_MANIFEST` (ID 24/1).

fn main() {
    println!("cargo:rerun-if-changed=../../assets/brand/colab-dashboard.ico");

    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../assets/brand/colab-dashboard.ico");
        res.set("ProductName", "Colab Dashboard");
        res.set(
            "FileDescription",
            "Colab Dashboard - Multi-Account Google Colab GPU/TPU Desktop Studio",
        );
        res.set(
            "LegalCopyright",
            "Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.",
        );
        if let Err(err) = res.compile() {
            println!("cargo:warning=Failed to embed Windows resources: {err}");
        }
    }
}
