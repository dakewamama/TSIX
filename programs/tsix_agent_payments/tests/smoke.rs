mod common;

use {anchor_lang::prelude::Pubkey, common::Fixture, tsix_agent_payments::TEST_MINT};

#[test]
fn test_mint_comes_from_build_configuration() {
    assert_ne!(TEST_MINT, Pubkey::default());
}

#[test]
fn program_loads_and_fixture_registers_agent() {
    let fx = Fixture::new();
    let address = Fixture::registration_address(
        &solana_signer::Signer::pubkey(&fx.owner),
        &solana_signer::Signer::pubkey(&fx.agent),
    );
    assert!(fx.registration(&address).is_some());
}
