// SPDX-License-Identifier: BSD-3-Clause
//!
//! Regenerates the profiles shipped in `profiles/` from the built-in models, so
//! the installer and the code can never disagree.
//!
//! ```text
//! cargo run -p x52-core --example gen_profiles
//! ```

use std::path::PathBuf;

use x52_core::profile::Profile;

fn main() {
    let out = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../profiles");
    std::fs::create_dir_all(&out).expect("create profiles dir");

    for (file, profile) in [
        ("Default.json", Profile::make_default()),
        ("Demo.json", Profile::make_example()),
    ] {
        let path = out.join(file);
        profile
            .save(&path)
            .unwrap_or_else(|e| panic!("{file}: {e}"));
        println!("wrote {}", path.display());
    }
}
