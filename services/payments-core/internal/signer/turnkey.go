package signer

import (
	"bytes"
	"context"
	"crypto/ecdh"
	"crypto/ecdsa"
	"crypto/elliptic"
	"crypto/rand"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"io"
	"math/big"
	"net/http"
	"net/url"
	"strconv"
	"strings"
	"time"

	"github.com/dakewamama/TSIX/services/payments-core/internal/settlement"
)

const (
	DefaultTurnkeyBaseURL         = "https://api.turnkey.com"
	StampHeaderName               = "X-Stamp"
	StampSchemeP256               = "SIGNATURE_SCHEME_TK_API_P256"
	ActivityTypeSignTransactionV2 = "ACTIVITY_TYPE_SIGN_TRANSACTION_V2"
	TransactionTypeSolana         = "TRANSACTION_TYPE_SOLANA"

	turnkeySignTransactionPath = "/public/v1/submit/sign_transaction"
	defaultTurnkeyTimeout      = 15 * time.Second
	maxTurnkeyResponseBytes    = 1 << 20
)

// TurnkeyConfig configures TurnkeySigner.
type TurnkeyConfig struct {
	BaseURL          string
	OrganizationID   string
	SignerPublicKey  string
	SignWith         string
	APIPrivateKey    *ecdsa.PrivateKey
	APIPrivateKeyHex string
	APIPublicKeyHex  string
	HTTPClient       *http.Client
	Now              func() time.Time
}

// TurnkeySigner submits Solana transactions to Turnkey with a P-256 X-Stamp
// header and cryptographically verifies the returned signed bytes.
type TurnkeySigner struct {
	baseURL       string
	orgID         string
	signWith      string
	pubkey        [32]byte
	apiPrivateKey *ecdsa.PrivateKey
	apiPublicHex  string
	httpClient    *http.Client
	now           func() time.Time
}

type turnkeyStamp struct {
	PublicKey string `json:"publicKey"`
	Scheme    string `json:"scheme"`
	Signature string `json:"signature"`
}

type turnkeySignTransactionRequest struct {
	Type           string                           `json:"type"`
	TimestampMs    string                           `json:"timestampMs"`
	OrganizationID string                           `json:"organizationId"`
	Parameters     turnkeySignTransactionParameters `json:"parameters"`
}

type turnkeySignTransactionParameters struct {
	SignWith            string `json:"signWith"`
	UnsignedTransaction string `json:"unsignedTransaction"`
	Type                string `json:"type"`
}

type turnkeyActivityResponse struct {
	Activity *turnkeyActivity `json:"activity"`
	Code     int              `json:"code"`
	Message  string           `json:"message"`
}

type turnkeyActivity struct {
	ID      string                 `json:"id"`
	Status  string                 `json:"status"`
	Result  *turnkeyActivityResult `json:"result"`
	Failure *turnkeyFailure        `json:"failure"`
}

type turnkeyActivityResult struct {
	SignTransactionResult *turnkeySignTransactionResult `json:"signTransactionResult"`
}

type turnkeySignTransactionResult struct {
	SignedTransaction string `json:"signedTransaction"`
}

type turnkeyFailure struct {
	Message string `json:"message"`
}

// NewTurnkeySigner validates cfg and constructs a TurnkeySigner.
func NewTurnkeySigner(cfg TurnkeyConfig) (*TurnkeySigner, error) {
	orgID := strings.TrimSpace(cfg.OrganizationID)
	if orgID == "" {
		return nil, fmt.Errorf("%w: organizationId is required", ErrInvalidConfig)
	}

	pubkey, err := settlement.DecodePubkey(strings.TrimSpace(cfg.SignerPublicKey))
	if err != nil {
		return nil, fmt.Errorf("%w: signerPublicKey: %v", ErrInvalidConfig, err)
	}

	baseURL := strings.TrimSpace(cfg.BaseURL)
	if baseURL == "" {
		baseURL = DefaultTurnkeyBaseURL
	}
	parsedURL, err := url.Parse(baseURL)
	if err != nil || (parsedURL.Scheme != "http" && parsedURL.Scheme != "https") || parsedURL.Host == "" {
		return nil, fmt.Errorf("%w: invalid baseURL %q", ErrInvalidConfig, cfg.BaseURL)
	}
	baseURL = strings.TrimRight(baseURL, "/")

	privKey, err := resolveP256PrivateKey(cfg.APIPrivateKey, cfg.APIPrivateKeyHex)
	if err != nil {
		return nil, err
	}

	compressedPub := elliptic.MarshalCompressed(elliptic.P256(), privKey.X, privKey.Y)
	pubHex := hex.EncodeToString(compressedPub)
	if expected := strings.ToLower(strings.TrimPrefix(strings.TrimSpace(cfg.APIPublicKeyHex), "0x")); expected != "" && expected != pubHex {
		return nil, fmt.Errorf("%w: apiPublicKeyHex does not match derived P-256 public key", ErrInvalidConfig)
	}

	signWith := strings.TrimSpace(cfg.SignWith)
	if signWith == "" {
		signWith = settlement.EncodePubkey(pubkey)
	}

	client := cfg.HTTPClient
	if client == nil {
		client = &http.Client{Timeout: defaultTurnkeyTimeout}
	}

	nowFn := cfg.Now
	if nowFn == nil {
		nowFn = time.Now
	}

	return &TurnkeySigner{
		baseURL:       baseURL,
		orgID:         orgID,
		signWith:      signWith,
		pubkey:        pubkey,
		apiPrivateKey: privKey,
		apiPublicHex:  pubHex,
		httpClient:    client,
		now:           nowFn,
	}, nil
}

// PublicKey returns the 32-byte Ed25519 Solana public key managed by Turnkey.
func (s *TurnkeySigner) PublicKey() [32]byte {
	return s.pubkey
}

// APIPublicKeyHex returns the lowercase hex-encoded compressed P-256 API key.
func (s *TurnkeySigner) APIPublicKeyHex() string {
	return s.apiPublicHex
}

// SignTransaction validates tx, submits it to Turnkey with a P-256 X-Stamp
// header, maps policy/approval/ambiguity responses to typed errors, and
// cryptographically verifies the returned signed transaction bytes.
func (s *TurnkeySigner) SignTransaction(ctx context.Context, tx []byte) (SignedTransaction, error) {
	if _, err := parseSolanaTx(tx, s.pubkey); err != nil {
		return SignedTransaction{}, err
	}

	reqBody := turnkeySignTransactionRequest{
		Type:           ActivityTypeSignTransactionV2,
		TimestampMs:    strconv.FormatInt(s.now().UnixMilli(), 10),
		OrganizationID: s.orgID,
		Parameters: turnkeySignTransactionParameters{
			SignWith:            s.signWith,
			UnsignedTransaction: hex.EncodeToString(tx),
			Type:                TransactionTypeSolana,
		},
	}

	bodyBytes, err := json.Marshal(reqBody)
	if err != nil {
		return SignedTransaction{}, fmt.Errorf("%w: marshal request: %v", ErrInvalidTransaction, err)
	}

	stampHeader, err := s.buildStamp(bodyBytes)
	if err != nil {
		return SignedTransaction{}, fmt.Errorf("%w: stamp request: %v", ErrInvalidConfig, err)
	}

	req, err := http.NewRequestWithContext(ctx, http.MethodPost, s.baseURL+turnkeySignTransactionPath, bytes.NewReader(bodyBytes))
	if err != nil {
		return SignedTransaction{}, fmt.Errorf("%w: build request: %v", ErrInvalidConfig, err)
	}
	req.Header.Set("Content-Type", "application/json")
	req.Header.Set(StampHeaderName, stampHeader)

	resp, err := s.httpClient.Do(req)
	if err != nil {
		return SignedTransaction{}, fmt.Errorf("%w: turnkey request failed: %v", ErrUnresolved, err)
	}
	defer resp.Body.Close()

	respBytes, err := io.ReadAll(io.LimitReader(resp.Body, maxTurnkeyResponseBytes))
	if err != nil {
		return SignedTransaction{}, fmt.Errorf("%w: read turnkey response: %v", ErrUnresolved, err)
	}

	if resp.StatusCode >= 500 || resp.StatusCode == http.StatusTooManyRequests || resp.StatusCode == http.StatusRequestTimeout {
		return SignedTransaction{}, fmt.Errorf("%w: turnkey returned HTTP %d", ErrUnresolved, resp.StatusCode)
	}

	var parsedResp turnkeyActivityResponse
	decodeErr := json.Unmarshal(respBytes, &parsedResp)

	if resp.StatusCode == http.StatusForbidden || resp.StatusCode == http.StatusBadRequest {
		if decodeErr == nil && parsedResp.Message != "" {
			return SignedTransaction{}, fmt.Errorf("%w: turnkey HTTP %d: %s", ErrRejected, resp.StatusCode, parsedResp.Message)
		}
		return SignedTransaction{}, fmt.Errorf("%w: turnkey HTTP %d", ErrRejected, resp.StatusCode)
	}
	if resp.StatusCode < 200 || resp.StatusCode >= 300 {
		if decodeErr == nil && parsedResp.Message != "" {
			return SignedTransaction{}, fmt.Errorf("%w: turnkey HTTP %d: %s", ErrRejected, resp.StatusCode, parsedResp.Message)
		}
		return SignedTransaction{}, fmt.Errorf("%w: turnkey HTTP %d", ErrRejected, resp.StatusCode)
	}

	if decodeErr != nil || parsedResp.Activity == nil {
		return SignedTransaction{}, fmt.Errorf("%w: malformed turnkey activity response", ErrInvalidResponse)
	}

	act := parsedResp.Activity
	switch act.Status {
	case "ACTIVITY_STATUS_COMPLETED":
		if act.Result == nil || act.Result.SignTransactionResult == nil || act.Result.SignTransactionResult.SignedTransaction == "" {
			return SignedTransaction{}, fmt.Errorf("%w: missing signedTransaction in completed activity %q", ErrInvalidResponse, act.ID)
		}
		signedHex := strings.TrimPrefix(strings.TrimSpace(act.Result.SignTransactionResult.SignedTransaction), "0x")
		signedBytes, err := hex.DecodeString(signedHex)
		if err != nil {
			return SignedTransaction{}, fmt.Errorf("%w: invalid signedTransaction hex: %v", ErrInvalidResponse, err)
		}
		verified, err := verifySignedTransaction(tx, signedBytes, s.pubkey)
		if err != nil {
			return SignedTransaction{}, err
		}
		verified.ActivityID = act.ID
		return verified, nil

	case "ACTIVITY_STATUS_REJECTED", "ACTIVITY_STATUS_FAILED":
		reason := act.Status
		if act.Failure != nil && act.Failure.Message != "" {
			reason = act.Failure.Message
		}
		return SignedTransaction{}, fmt.Errorf("%w: activity %q: %s", ErrRejected, act.ID, reason)

	case "ACTIVITY_STATUS_CONSENSUS_NEEDED":
		return SignedTransaction{}, fmt.Errorf("%w: activity %q requires consensus approval", ErrRequiresApproval, act.ID)

	case "ACTIVITY_STATUS_PENDING", "ACTIVITY_STATUS_CREATED":
		return SignedTransaction{}, fmt.Errorf("%w: activity %q has status %s", ErrUnresolved, act.ID, act.Status)

	default:
		return SignedTransaction{}, fmt.Errorf("%w: unexpected activity status %q", ErrInvalidResponse, act.Status)
	}
}

func (s *TurnkeySigner) buildStamp(body []byte) (string, error) {
	digest := sha256.Sum256(body)
	derSig, err := ecdsa.SignASN1(rand.Reader, s.apiPrivateKey, digest[:])
	if err != nil {
		return "", err
	}
	stamp := turnkeyStamp{
		PublicKey: s.apiPublicHex,
		Scheme:    StampSchemeP256,
		Signature: hex.EncodeToString(derSig),
	}
	stampJSON, err := json.Marshal(stamp)
	if err != nil {
		return "", err
	}
	return base64.RawURLEncoding.EncodeToString(stampJSON), nil
}

// VerifyStamp verifies a Turnkey X-Stamp header against the raw request body
// and expected compressed P-256 public key hex.
func VerifyStamp(stampHeader string, body []byte, expectedPubKeyHex string) error {
	raw, err := base64.RawURLEncoding.DecodeString(stampHeader)
	if err != nil {
		return fmt.Errorf("decode stamp base64url: %w", err)
	}
	var stamp turnkeyStamp
	if err := json.Unmarshal(raw, &stamp); err != nil {
		return fmt.Errorf("decode stamp json: %w", err)
	}
	if stamp.Scheme != StampSchemeP256 {
		return fmt.Errorf("unexpected stamp scheme %q", stamp.Scheme)
	}
	expected := strings.ToLower(strings.TrimPrefix(strings.TrimSpace(expectedPubKeyHex), "0x"))
	if expected != "" && strings.ToLower(stamp.PublicKey) != expected {
		return fmt.Errorf("stamp publicKey %q does not match expected %q", stamp.PublicKey, expected)
	}
	pubBytes, err := hex.DecodeString(stamp.PublicKey)
	if err != nil {
		return fmt.Errorf("decode stamp publicKey hex: %w", err)
	}
	x, y := elliptic.UnmarshalCompressed(elliptic.P256(), pubBytes)
	if x == nil || y == nil {
		return fmt.Errorf("invalid compressed P-256 public key")
	}
	sigBytes, err := hex.DecodeString(stamp.Signature)
	if err != nil {
		return fmt.Errorf("decode stamp signature hex: %w", err)
	}
	digest := sha256.Sum256(body)
	pub := &ecdsa.PublicKey{Curve: elliptic.P256(), X: x, Y: y}
	if !ecdsa.VerifyASN1(pub, digest[:], sigBytes) {
		return fmt.Errorf("invalid P-256 stamp signature")
	}
	return nil
}

func resolveP256PrivateKey(key *ecdsa.PrivateKey, hexKey string) (*ecdsa.PrivateKey, error) {
	if key != nil {
		if key.Curve != elliptic.P256() || key.D == nil || key.X == nil || key.Y == nil {
			return nil, fmt.Errorf("%w: apiPrivateKey must be a valid P-256 ECDSA key", ErrInvalidConfig)
		}
		return key, nil
	}

	cleaned := strings.TrimPrefix(strings.TrimSpace(hexKey), "0x")
	if cleaned == "" {
		return nil, fmt.Errorf("%w: apiPrivateKey or apiPrivateKeyHex is required", ErrInvalidConfig)
	}
	raw, err := hex.DecodeString(cleaned)
	if err != nil || len(raw) != 32 {
		return nil, fmt.Errorf("%w: apiPrivateKeyHex must be 32-byte hex", ErrInvalidConfig)
	}
	ecdhKey, err := ecdh.P256().NewPrivateKey(raw)
	if err != nil {
		return nil, fmt.Errorf("%w: invalid P-256 private key scalar: %v", ErrInvalidConfig, err)
	}
	uncompressed := ecdhKey.PublicKey().Bytes()
	if len(uncompressed) != 65 || uncompressed[0] != 0x04 {
		return nil, fmt.Errorf("%w: unexpected P-256 public key encoding", ErrInvalidConfig)
	}
	return &ecdsa.PrivateKey{
		PublicKey: ecdsa.PublicKey{
			Curve: elliptic.P256(),
			X:     new(big.Int).SetBytes(uncompressed[1:33]),
			Y:     new(big.Int).SetBytes(uncompressed[33:65]),
		},
		D: new(big.Int).SetBytes(raw),
	}, nil
}
