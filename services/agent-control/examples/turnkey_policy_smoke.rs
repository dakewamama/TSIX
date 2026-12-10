use std::{env, fs, io};

use agent_control::signer::{Signer, SignerError, TurnkeySigner};

const MEMO_PROGRAM: &str = "MemoSq4gqABAXKb96qnH8TysNcWxMyWCqXgDLGmfcHr";

fn public_key(value: &str) -> Result<[u8; 32], io::Error> {
    let mut bytes = [0; 32];
    if bs58::decode(value).onto(&mut bytes).ok() != Some(32) {
        return Err(io::Error::other("expected 32 bytes in Base58"));
    }
    Ok(bytes)
}

fn sign_only_transaction(wallet: &[u8; 32], blockhash: &[u8; 32], program: &[u8; 32]) -> Vec<u8> {
    let mut transaction = vec![0; 65];
    transaction[0] = 1;
    transaction.extend([1, 0, 1, 2]);
    transaction.extend(wallet);
    transaction.extend(program);
    transaction.extend(blockhash);
    transaction.extend([1, 1, 0, 0]);
    transaction
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let suborg = env::var("TURNKEY_TEST_SUBORG")?;
    let user = env::var("TURNKEY_TEST_USER")?;
    let wallet = env::var("TURNKEY_TEST_WALLET")?;
    let program = public_key(&env::var("TURNKEY_TEST_PROGRAM")?)?;
    let blockhash = public_key(&env::var("TURNKEY_TEST_DEVNET_BLOCKHASH")?)?;
    let wallet_key = public_key(&wallet)?;
    let foreign = public_key(MEMO_PROGRAM)?;
    if program == foreign || program == wallet_key || blockhash == [0; 32] {
        return Err(io::Error::other("invalid policy smoke test inputs").into());
    }
    let api_key = fs::read_to_string(env::var("TURNKEY_TEST_API_KEY_FILE")?)?;
    let signer = TurnkeySigner::connect(suborg, &user, wallet, api_key.trim()).await?;
    drop(api_key);
    let allowed = sign_only_transaction(&wallet_key, &blockhash, &program);
    let refused = sign_only_transaction(&wallet_key, &blockhash, &foreign);
    signer.sign(&allowed).await?;
    match signer.sign(&refused).await {
        Err(SignerError::Rejected) => {
            println!("Turnkey signed the allowlisted transaction and rejected the foreign-program transaction.");
            Ok(())
        }
        Ok(_) => Err(io::Error::other("Turnkey signed a foreign-program transaction").into()),
        Err(error) => Err(error.into()),
    }
}
