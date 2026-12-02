use anchor_lang::{
    prelude::*,
    system_program::{
        self, allocate, assign, create_account, transfer, Allocate, Assign, CreateAccount, Transfer,
    },
};

/// Whether a program-derived account has already been initialized by this program.
pub fn is_initialized_by_program(account: &AccountInfo) -> bool {
    *account.owner == crate::ID && !account.data_is_empty()
}

/// Creates a program-owned PDA paid for by `payer`.
///
/// A PDA that was prefunded while still system-owned cannot go through
/// `create_account`, so it is topped up to rent exemption, then allocated and
/// assigned with the PDA's own signature (spec IX-01 and IX-02 CPIs).
pub fn create_pda<'info>(
    payer: &AccountInfo<'info>,
    target: &AccountInfo<'info>,
    space: usize,
    signer_seeds: &[&[u8]],
) -> Result<()> {
    let rent = Rent::get()?.minimum_balance(space);
    let signer = &[signer_seeds];
    let current = target.lamports();

    if current == 0 {
        return create_account(
            CpiContext::new_with_signer(
                system_program::ID,
                CreateAccount {
                    from: payer.clone(),
                    to: target.clone(),
                },
                signer,
            ),
            rent,
            space as u64,
            &crate::ID,
        );
    }

    let top_up = rent.saturating_sub(current);
    if top_up > 0 {
        transfer(
            CpiContext::new(
                system_program::ID,
                Transfer {
                    from: payer.clone(),
                    to: target.clone(),
                },
            ),
            top_up,
        )?;
    }
    allocate(
        CpiContext::new_with_signer(
            system_program::ID,
            Allocate {
                account_to_allocate: target.clone(),
            },
            signer,
        ),
        space as u64,
    )?;
    assign(
        CpiContext::new_with_signer(
            system_program::ID,
            Assign {
                account_to_assign: target.clone(),
            },
            signer,
        ),
        &crate::ID,
    )
}

/// Serializes an Anchor account, discriminator included, into a freshly created PDA.
pub fn write_account<T: AccountSerialize>(target: &AccountInfo, value: &T) -> Result<()> {
    let mut data = target.try_borrow_mut_data()?;
    let mut cursor: &mut [u8] = &mut data;
    value.try_serialize(&mut cursor)
}
