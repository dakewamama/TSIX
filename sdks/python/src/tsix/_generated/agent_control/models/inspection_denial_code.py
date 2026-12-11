from enum import StrEnum


class InspectionDenialCode(StrEnum):
    ACCOUNT_FROM_LOOKUP_TABLE = "account_from_lookup_table"
    AMOUNT_ABOVE_LIMIT = "amount_above_limit"
    AMOUNT_MISMATCH = "amount_mismatch"
    AUTHORITY_MISMATCH = "authority_mismatch"
    DECIMALS_MISMATCH = "decimals_mismatch"
    DESTINATION_MISMATCH = "destination_mismatch"
    DUPLICATE_COMPUTE_BUDGET_INSTRUCTION = "duplicate_compute_budget_instruction"
    FEE_PAYER_MISMATCH = "fee_payer_mismatch"
    MALFORMED_INSTRUCTION = "malformed_instruction"
    MINT_MISMATCH = "mint_mismatch"
    MINT_NOT_ALLOWED = "mint_not_allowed"
    MULTIPLE_TRANSFERS = "multiple_transfers"
    NO_TRANSFER = "no_transfer"
    POLICY_CLOSED = "policy_closed"
    POLICY_REVOKED = "policy_revoked"
    PRIORITY_FEE_ABOVE_CAP = "priority_fee_above_cap"
    PROGRAM_FROM_LOOKUP_TABLE = "program_from_lookup_table"
    SOURCE_MISMATCH = "source_mismatch"
    UNCHECKED_TRANSFER = "unchecked_transfer"
    UNKNOWN_PROGRAM = "unknown_program"
    UNSUPPORTED_COMPUTE_BUDGET_INSTRUCTION = "unsupported_compute_budget_instruction"
    UNSUPPORTED_TOKEN_INSTRUCTION = "unsupported_token_instruction"

    def __str__(self) -> str:
        return str(self.value)
