from enum import StrEnum


class PaymentIntentPaymentMode(StrEnum):
    IMMEDIATE = "immediate"
    METERED_SESSION = "metered_session"

    def __str__(self) -> str:
        return str(self.value)
