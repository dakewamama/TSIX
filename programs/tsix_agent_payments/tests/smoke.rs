use {
    anchor_lang::{
        prelude::Pubkey,
        solana_program::{instruction::Instruction, system_program},
        InstructionData, ToAccountMetas,
    },
    litesvm::LiteSVM,
    solana_keypair::Keypair,
    solana_message::{Message, VersionedMessage},
    solana_signer::Signer,
    solana_transaction::versioned::VersionedTransaction,
    tsix_agent_payments::{AGENT_SEED, TEST_MINT},
};

fn load_program() -> LiteSVM {
    let mut svm = LiteSVM::new();
    let bytes = include_bytes!(concat!(
        env!("CARGO_TARGET_TMPDIR"),
        "/../deploy/tsix_agent_payments.so"
    ));
    svm.add_program(tsix_agent_payments::id(), bytes).unwrap();
    svm
}

#[test]
fn test_mint_comes_from_build_configuration() {
    assert_ne!(TEST_MINT, Pubkey::default());
}

#[test]
fn program_loads_and_register_agent_is_not_implemented_yet() {
    let mut svm = load_program();
    let owner = Keypair::new();
    let agent = Keypair::new().pubkey();
    svm.airdrop(&owner.pubkey(), 1_000_000_000).unwrap();

    let (registration, _) = Pubkey::find_program_address(
        &[AGENT_SEED, owner.pubkey().as_ref(), agent.as_ref()],
        &tsix_agent_payments::id(),
    );
    let ix = Instruction::new_with_bytes(
        tsix_agent_payments::id(),
        &tsix_agent_payments::instruction::RegisterAgent { agent }.data(),
        tsix_agent_payments::accounts::RegisterAgent {
            owner: owner.pubkey(),
            registration,
            system_program: system_program::ID,
        }
        .to_account_metas(None),
    );
    let msg = Message::new_with_blockhash(&[ix], Some(&owner.pubkey()), &svm.latest_blockhash());
    let tx = VersionedTransaction::try_new(VersionedMessage::Legacy(msg), &[&owner]).unwrap();

    let err = svm.send_transaction(tx).unwrap_err();
    let logs = err.meta.logs.join("\n");
    assert!(logs.contains("NotImplemented"), "unexpected logs:\n{logs}");
}
