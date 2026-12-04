from enum import StrEnum


class PaymentIntentResponseStatus(StrEnum):
    CANCELED = "canceled"
    EXPIRED = "expired"
    FAILED = "failed"
    PROCESSING = "processing"
    REFUNDED = "refunded"
    REFUND_PENDING = "refund_pending"
    REQUIRES_ACTION = "requires_action"
    REQUIRES_PAYMENT = "requires_payment"
    SUCCEEDED = "succeeded"

    def __str__(self) -> str:
        return str(self.value)
