from enum import StrEnum


class SolanaNetwork(StrEnum):
    SOLANA_DEVNET = "solana-devnet"
    SOLANA_LOCALNET = "solana-localnet"

    def __str__(self) -> str:
        return str(self.value)
