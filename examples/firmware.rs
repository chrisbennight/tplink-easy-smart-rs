//! Inspect the sender profiles, or validate one extracted release offline.
//! The digest must come from trusted metadata independent of the input.
use std::io::Read;
use tplink_easy_smart::firmware::{Image, PROFILES, Release, Workflow};

fn main() -> Result<(), &'static str> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.is_empty() {
        for p in PROFILES {
            println!(
                "{}  single {:?}  batch {:?}  {}",
                p.hardware,
                p.single,
                p.batch,
                p.path()
            );
        }
        return Ok(());
    }
    let [mode, hardware, build, digest] = args.as_slice() else {
        return Err(
            "Expected single or batch, hardware label, full build and SHA-256. Pipe the extracted .bin into stdin.",
        );
    };
    let workflow = match mode.as_str() {
        "single" => Workflow::Single,
        "batch" => Workflow::Batch,
        _ => return Err("Expected single or batch"),
    };
    if digest.len() != 64 || !digest.is_ascii() {
        return Err("Expected a SHA-256 hex digest");
    }
    let mut sha256 = [0u8; 32];
    for (i, byte) in sha256.iter_mut().enumerate() {
        *byte =
            u8::from_str_radix(&digest[2 * i..2 * i + 2], 16).map_err(|_| "Invalid hex digest")?;
    }
    let mut file = Vec::new();
    std::io::stdin()
        .read_to_end(&mut file)
        .map_err(|_| "Could not read image")?;
    let release = Release {
        hardware,
        build,
        sha256,
    };
    Image::validate_for(workflow, release, "upgrade.bin", &file)
        .map_err(|_| "Release does not match the selected profile")?;
    println!("Offline checks passed. Device eligibility still requires preflight.");
    Ok(())
}
