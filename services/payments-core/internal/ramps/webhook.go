package ramps

import (
	"bytes"
	"crypto/ecdsa"
	"crypto/hmac"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"strings"
	"time"
)

// CircleWebhookEvent is the normalized representation of a Circle Mint webhook callback.
type CircleWebhookEvent struct {
	NotificationID   string
	NotificationType string
	Direction        Direction
	Transfer         Transfer
	RawStatus        string
	Timestamp        time.Time
}

// VerifyCircleWebhookECDSA verifies a Circle webhook body against an ASN.1 DER
// base64-encoded ECDSA-SHA256 signature (e.g. X-Circle-Signature).
func VerifyCircleWebhookECDSA(body []byte, signatureBase64 string, pubKey *ecdsa.PublicKey) error {
	if pubKey == nil {
		return fmt.Errorf("%w: public key is required", ErrInvalidWebhook)
	}
	sigB64 := strings.TrimSpace(signatureBase64)
	if sigB64 == "" {
		return fmt.Errorf("%w: signature is required", ErrInvalidWebhook)
	}
	sig, err := base64.StdEncoding.DecodeString(sigB64)
	if err != nil {
		return fmt.Errorf("%w: invalid base64 signature", ErrInvalidWebhook)
	}
	digest := sha256.Sum256(body)
	if !ecdsa.VerifyASN1(pubKey, digest[:], sig) {
		return fmt.Errorf("%w: ECDSA signature verification failed", ErrInvalidWebhook)
	}
	return nil
}

// VerifyCircleWebhookHMAC verifies a webhook body against a hex-encoded HMAC-SHA256
// signature in constant time.
func VerifyCircleWebhookHMAC(body []byte, signatureHex string, secret []byte) error {
	if len(secret) == 0 {
		return fmt.Errorf("%w: webhook secret is required", ErrInvalidWebhook)
	}
	sigHex := strings.TrimSpace(strings.TrimPrefix(signatureHex, "sha256="))
	if sigHex == "" {
		return fmt.Errorf("%w: signature is required", ErrInvalidWebhook)
	}
	provided, err := hex.DecodeString(sigHex)
	if err != nil {
		return fmt.Errorf("%w: invalid hex signature", ErrInvalidWebhook)
	}

	mac := hmac.New(sha256.New, secret)
	mac.Write(body)
	expected := mac.Sum(nil)
	if !hmac.Equal(provided, expected) {
		return fmt.Errorf("%w: HMAC signature verification failed", ErrInvalidWebhook)
	}
	return nil
}

// ParseCircleWebhook validates the structure of a Circle Mint webhook payload
// (supporting both direct JSON notifications and SNS-wrapped Notification envelopes)
// and normalizes it into a CircleWebhookEvent.
func ParseCircleWebhook(body []byte, asset Asset) (CircleWebhookEvent, error) {
	if err := asset.Validate(); err != nil {
		return CircleWebhookEvent{}, err
	}
	if len(bytes.TrimSpace(body)) == 0 {
		return CircleWebhookEvent{}, fmt.Errorf("%w: empty webhook body", ErrInvalidWebhook)
	}

	var sns circleSNSEnvelope
	if err := json.Unmarshal(body, &sns); err != nil {
		return CircleWebhookEvent{}, fmt.Errorf("%w: malformed JSON", ErrInvalidWebhook)
	}

	notificationBytes := body
	notificationID := ""
	var ts time.Time
	if sns.Type != "" {
		if sns.Type != "Notification" {
			return CircleWebhookEvent{}, fmt.Errorf("%w: unsupported SNS envelope type %q", ErrInvalidWebhook, sns.Type)
		}
		if strings.TrimSpace(sns.Message) == "" {
			return CircleWebhookEvent{}, fmt.Errorf("%w: SNS envelope missing Message", ErrInvalidWebhook)
		}
		notificationBytes = []byte(sns.Message)
		notificationID = sns.MessageID
		ts = parseRFC3339(sns.Timestamp)
	}

	var payload circleNotificationPayload
	if err := json.Unmarshal(notificationBytes, &payload); err != nil {
		return CircleWebhookEvent{}, fmt.Errorf("%w: malformed circle notification message", ErrInvalidWebhook)
	}

	if strings.TrimSpace(payload.NotificationType) == "" {
		return CircleWebhookEvent{}, fmt.Errorf("%w: missing notificationType", ErrInvalidWebhook)
	}

	switch strings.ToLower(strings.TrimSpace(payload.NotificationType)) {
	case "transfers":
		if payload.Transfer == nil {
			return CircleWebhookEvent{}, fmt.Errorf("%w: transfers notification missing transfer object", ErrInvalidWebhook)
		}
		if strings.TrimSpace(payload.Transfer.ID) == "" {
			return CircleWebhookEvent{}, fmt.Errorf("%w: transfer missing id", ErrInvalidWebhook)
		}
		transfer, err := normalizeCircleTransfer(*payload.Transfer, DirectionOnRamp, asset)
		if err != nil {
			return CircleWebhookEvent{}, fmt.Errorf("%w: %w", ErrInvalidWebhook, err)
		}
		if notificationID == "" {
			notificationID = payload.Transfer.ID
		}
		return CircleWebhookEvent{
			NotificationID:   notificationID,
			NotificationType: payload.NotificationType,
			Direction:        DirectionOnRamp,
			Transfer:         transfer,
			RawStatus:        payload.Transfer.Status,
			Timestamp:        ts,
		}, nil

	case "payouts":
		if payload.Payout == nil {
			return CircleWebhookEvent{}, fmt.Errorf("%w: payouts notification missing payout object", ErrInvalidWebhook)
		}
		if strings.TrimSpace(payload.Payout.ID) == "" {
			return CircleWebhookEvent{}, fmt.Errorf("%w: payout missing id", ErrInvalidWebhook)
		}
		transfer, err := normalizeCirclePayout(*payload.Payout, asset)
		if err != nil {
			return CircleWebhookEvent{}, fmt.Errorf("%w: %w", ErrInvalidWebhook, err)
		}
		if notificationID == "" {
			notificationID = payload.Payout.ID
		}
		return CircleWebhookEvent{
			NotificationID:   notificationID,
			NotificationType: payload.NotificationType,
			Direction:        DirectionOffRamp,
			Transfer:         transfer,
			RawStatus:        payload.Payout.Status,
			Timestamp:        ts,
		}, nil

	default:
		return CircleWebhookEvent{}, fmt.Errorf("%w: unsupported notificationType %q", ErrInvalidWebhook, payload.NotificationType)
	}
}

type circleSNSEnvelope struct {
	Type      string `json:"Type"`
	MessageID string `json:"MessageId"`
	Message   string `json:"Message"`
	Timestamp string `json:"Timestamp"`
}

type circleNotificationPayload struct {
	ClientID         string              `json:"clientId"`
	NotificationType string              `json:"notificationType"`
	Version          int                 `json:"version"`
	Transfer         *circleTransferData `json:"transfer,omitempty"`
	Payout           *circlePayoutData   `json:"payout,omitempty"`
}
