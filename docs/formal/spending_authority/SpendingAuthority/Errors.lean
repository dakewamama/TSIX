namespace SpendingAuthority

/-- Named error taxonomy for the Shared Stablecoin Spending Authority model.
    Mirrored 1:1 in the Rust accounting engine. -/
inductive Error where
  | policyAlreadyInitialized
  | policyNotInitialized
  | invalidInitialState
  | unsupportedTokenProgram
  | invalidMint
  | invalidLimit
  | invalidAmount
  | invalidBump
  | invalidIdentifier
  | unauthorized
  | invalidRecipient
  | grantAlreadyExists
  | grantNotFound
  | grantInactive
  | paymentIdAlreadyUsed
  | sessionIdAlreadyUsed
  | sessionNotFound
  | sessionNotOpen
  | invalidExpiry
  | sessionExpired
  | exceedsSessionMaximum
  | orgLimitExceeded
  | grantLimitExceeded
  | insufficientUnreservedLiquidity
  | arithmeticOverflow
  deriving Repr, DecidableEq

end SpendingAuthority
