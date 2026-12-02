use std::{env, fs, path::PathBuf};

const BASE58: &str = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";

fn main() {
    println!("cargo:rerun-if-env-changed=TSIX_TEST_MINT");
    println!("cargo:rerun-if-changed=test-mint.toml");

    let mint = match env::var("TSIX_TEST_MINT") {
        Ok(value) if !value.trim().is_empty() => value.trim().to_string(),
        _ => read_config_mint(),
    };

    let valid_chars = mint.chars().all(|c| BASE58.contains(c));
    if !valid_chars || !(32..=44).contains(&mint.len()) {
        panic!("TSIX test mint `{mint}` is not a base58 public key");
    }

    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR is set by cargo"));
    fs::write(
        out.join("test_mint.rs"),
        format!("pub const TEST_MINT: Pubkey = pubkey!(\"{mint}\");\n"),
    )
    .expect("write test_mint.rs");
}

fn read_config_mint() -> String {
    let raw = fs::read_to_string("test-mint.toml").expect("read test-mint.toml");
    raw.lines()
        .map(str::trim)
        .find_map(|line| {
            let rest = line.strip_prefix("mint")?.trim_start().strip_prefix('=')?;
            Some(rest.trim().trim_matches('"').to_string())
        })
        .expect("test-mint.toml must define mint = \"<pubkey>\"")
}
