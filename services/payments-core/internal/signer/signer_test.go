package signer

import (
	"bytes"
	"context"
	"crypto/ecdsa"
	"crypto/ed25519"
	"crypto/elliptic"
	"crypto/rand"
	"encoding/hex"
	"encoding/json"
	"errors"
	"io"
	"net/http"
	"net/http/httptest"
	"testing"
	"time"

	"github.com/dakewamama/TSIX/services/payments-core/internal/settlement"
)

func mustGenerateEd25519(t *testing.T) (ed25519.PublicKey, ed25519.PrivateKey) {
	t.Helper()
	pub, priv, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatalf("generate ed25519 key: %v", err)
	}
	return pub, priv
}

func mustGenerateP256(t *testing.T) *ecdsa.PrivateKey {
	t.Helper()
	key, err := ecdsa.GenerateKey(elliptic.P256(), rand.Reader)
	if err != nil {
		t.Fatalf("generate p256 key: %v", err)
	}
	return key
}

// buildSolanaTx builds a minimal valid Solana wire transaction (legacy or v0)
// with the given required signers, extra unsigned static accounts, and
// instruction data. Optional prefilledSigs maps signer slot index to 64-byte sig.
func buildSolanaTx(t *testing.T, versioned bool, signers []ed25519.PublicKey, unsignedAccounts []ed25519.PublicKey, ixData []byte, prefilledSigs map[int][64]byte) []byte {
	t.Helper()
	var buf bytes.Buffer

	// Compact-u16 signature count (valid for < 128 signers).
	buf.WriteByte(byte(len(signers)))
	for i := range signers {
		var sig [64]byte
		if pre, ok := prefilledSigs[i]; ok {
			sig = pre
		}
		buf.Write(sig[:])
	}

	if versioned {
		buf.WriteByte(0x80) // v0 prefix
	}
	// Message header: numRequiredSignatures, numReadonlySigned, numReadonlyUnsigned.
	buf.WriteByte(byte(len(signers)))
	buf.WriteByte(0)
	buf.WriteByte(1)

	allAccounts := make([]ed25519.PublicKey, 0, len(signers)+len(unsignedAccounts))
	allAccounts = append(allAccounts, signers...)
	allAccounts = append(allAccounts, unsignedAccounts...)

	buf.WriteByte(byte(len(allAccounts)))
	for _, acc := range allAccounts {
		buf.Write(acc)
	}

	// Recent blockhash (32 bytes).
	var blockhash [32]byte
	for i := range blockhash {
		blockhash[i] = byte(i + 1)
	}
	buf.Write(blockhash[:])

	// One compiled instruction targeting the last account (program ID).
	buf.WriteByte(1) // instruction count
	buf.WriteByte(byte(len(allAccounts) - 1))
	buf.WriteByte(1) // account index count
	buf.WriteByte(0) // account index 0
	buf.WriteByte(byte(len(ixData)))
	buf.Write(ixData)

	if versioned {
		buf.WriteByte(0) // 0 address table lookups
	}

	return buf.Bytes()
}

func TestLocalKeypairSigner_SignsAndVerifies(t *testing.T) {
	pub, priv := mustGenerateEd25519(t)
	programPub, _ := mustGenerateEd25519(t)

	s, err := NewLocalKeypairSigner(LocalConfig{
		Network:    "localnet",
		PrivateKey: priv,
	})
	if err != nil {
		t.Fatalf("NewLocalKeypairSigner: %v", err)
	}

	var expectedPub [32]byte
	copy(expectedPub[:], pub)
	if s.PublicKey() != expectedPub {
		t.Fatalf("PublicKey mismatch")
	}

	unsignedTx := buildSolanaTx(t, false, []ed25519.PublicKey{pub}, []ed25519.PublicKey{programPub}, []byte{1, 2, 3, 4}, nil)
	signed, err := s.SignTransaction(context.Background(), unsignedTx)
	if err != nil {
		t.Fatalf("SignTransaction: %v", err)
	}
	if signed.Slot != 0 {
		t.Fatalf("expected slot 0, got %d", signed.Slot)
	}
	if signed.SignatureBase58 != settlement.EncodeBase58(signed.Signature[:]) {
		t.Fatalf("SignatureBase58 mismatch")
	}
	// Verify Ed25519 signature directly over message bytes (after 1-byte count + 64-byte sig).
	if !ed25519.Verify(pub, unsignedTx[65:], signed.Signature[:]) {
		t.Fatalf("ed25519.Verify failed on signed transaction")
	}
	if !bytes.Equal(unsignedTx[65:], signed.Raw[65:]) {
		t.Fatalf("message bytes were altered")
	}
}

func TestLocalKeypairSigner_MultiSignerAndVersionedV0(t *testing.T) {
	coPub, _ := mustGenerateEd25519(t)
	signerPub, signerPriv := mustGenerateEd25519(t)
	programPub, _ := mustGenerateEd25519(t)

	var coSig [64]byte
	for i := range coSig {
		coSig[i] = 0xaa
	}

	s, err := NewLocalKeypairSigner(LocalConfig{
		Network:    "devnet",
		PrivateKey: signerPriv,
	})
	if err != nil {
		t.Fatalf("NewLocalKeypairSigner: %v", err)
	}

	unsignedTx := buildSolanaTx(
		t,
		true,
		[]ed25519.PublicKey{coPub, signerPub},
		[]ed25519.PublicKey{programPub},
		[]byte{9, 8, 7},
		map[int][64]byte{0: coSig},
	)

	signed, err := s.SignTransaction(context.Background(), unsignedTx)
	if err != nil {
		t.Fatalf("SignTransaction: %v", err)
	}
	if signed.Slot != 1 {
		t.Fatalf("expected slot 1, got %d", signed.Slot)
	}
	// Slot 0 co-signer signature must be preserved byte-for-byte.
	if !bytes.Equal(signed.Raw[1:65], coSig[:]) {
		t.Fatalf("co-signer slot 0 was modified")
	}
	// Slot 1 signature must match returned signature and verify against v0 message.
	if !bytes.Equal(signed.Raw[65:129], signed.Signature[:]) {
		t.Fatalf("slot 1 bytes do not match Signature")
	}
	if !ed25519.Verify(signerPub, unsignedTx[129:], signed.Signature[:]) {
		t.Fatalf("ed25519.Verify failed for v0 transaction")
	}
}

func TestLocalKeypairSigner_RejectsMainnetAndInvalidConfig(t *testing.T) {
	_, priv := mustGenerateEd25519(t)

	cases := []struct {
		name string
		cfg  LocalConfig
	}{
		{name: "mainnet", cfg: LocalConfig{Network: "mainnet", PrivateKey: priv}},
		{name: "solana-mainnet", cfg: LocalConfig{Network: "solana-mainnet", PrivateKey: priv}},
		{name: "mainnet-beta", cfg: LocalConfig{Network: "mainnet-beta", PrivateKey: priv}},
		{name: "empty network", cfg: LocalConfig{Network: "", PrivateKey: priv}},
		{name: "unknown network", cfg: LocalConfig{Network: "testnet", PrivateKey: priv}},
		{name: "short private key", cfg: LocalConfig{Network: "localnet", PrivateKey: []byte("too-short")}},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			_, err := NewLocalKeypairSigner(tc.cfg)
			if !errors.Is(err, ErrInvalidConfig) {
				t.Fatalf("expected ErrInvalidConfig, got %v", err)
			}
		})
	}
}

func TestLocalKeypairSigner_RejectsWrongSignerPubkeyAndMalformedTx(t *testing.T) {
	_, priv := mustGenerateEd25519(t)
	otherPub, _ := mustGenerateEd25519(t)
	signerPub := priv.Public().(ed25519.PublicKey)

	s, err := NewLocalKeypairSigner(LocalConfig{
		Network:    "localnet",
		PrivateKey: priv,
	})
	if err != nil {
		t.Fatalf("NewLocalKeypairSigner: %v", err)
	}

	// Signer pubkey is present only as an unsigned account, not in required signers.
	wrongSignerTx := buildSolanaTx(t, false, []ed25519.PublicKey{otherPub}, []ed25519.PublicKey{signerPub}, []byte{1}, nil)
	if _, err := s.SignTransaction(context.Background(), wrongSignerTx); !errors.Is(err, ErrInvalidTransaction) {
		t.Fatalf("expected ErrInvalidTransaction for wrong signer pubkey, got %v", err)
	}

	// Empty and truncated transactions.
	for _, bad := range [][]byte{nil, {}, {0}, {1, 2, 3}} {
		if _, err := s.SignTransaction(context.Background(), bad); !errors.Is(err, ErrInvalidTransaction) {
			t.Fatalf("expected ErrInvalidTransaction for malformed tx %x, got %v", bad, err)
		}
	}
}

func TestTurnkeySigner_StampsAndVerifiesValidResponse(t *testing.T) {
	solPub, solPriv := mustGenerateEd25519(t)
	programPub, _ := mustGenerateEd25519(t)
	apiKey := mustGenerateP256(t)
	apiPrivHex := hex.EncodeToString(apiKey.D.FillBytes(make([]byte, 32)))
	apiPubHex := hex.EncodeToString(elliptic.MarshalCompressed(elliptic.P256(), apiKey.X, apiKey.Y))

	var solPubArr [32]byte
	copy(solPubArr[:], solPub)
	solPubBase58 := settlement.EncodePubkey(solPubArr)

	unsignedTx := buildSolanaTx(t, false, []ed25519.PublicKey{solPub}, []ed25519.PublicKey{programPub}, []byte{42, 43}, nil)

	var gotStamp string
	var gotBody []byte
	var gotPath string

	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		gotPath = r.URL.Path
		gotStamp = r.Header.Get(StampHeaderName)
		var err error
		gotBody, err = io.ReadAll(r.Body)
		if err != nil {
			t.Errorf("read request body: %v", err)
			w.WriteHeader(http.StatusInternalServerError)
			return
		}

		if err := VerifyStamp(gotStamp, gotBody, apiPubHex); err != nil {
			t.Errorf("VerifyStamp failed: %v", err)
			w.WriteHeader(http.StatusUnauthorized)
			return
		}

		var req turnkeySignTransactionRequest
		if err := json.Unmarshal(gotBody, &req); err != nil {
			t.Errorf("unmarshal request: %v", err)
			w.WriteHeader(http.StatusBadRequest)
			return
		}
		if req.Type != ActivityTypeSignTransactionV2 {
			t.Errorf("unexpected activity type %q", req.Type)
		}
		if req.Parameters.Type != TransactionTypeSolana {
			t.Errorf("unexpected transaction type %q", req.Parameters.Type)
		}
		if req.OrganizationID != "org-test-123" {
			t.Errorf("unexpected org id %q", req.OrganizationID)
		}
		if req.Parameters.SignWith != solPubBase58 {
			t.Errorf("unexpected signWith %q", req.Parameters.SignWith)
		}

		rawTx, err := hex.DecodeString(req.Parameters.UnsignedTransaction)
		if err != nil {
			t.Errorf("decode unsignedTransaction: %v", err)
			w.WriteHeader(http.StatusBadRequest)
			return
		}
		signed := make([]byte, len(rawTx))
		copy(signed, rawTx)
		sig := ed25519.Sign(solPriv, rawTx[65:])
		copy(signed[1:65], sig)

		w.Header().Set("Content-Type", "application/json")
		_ = json.NewEncoder(w).Encode(map[string]any{
			"activity": map[string]any{
				"id":     "act-001",
				"status": "ACTIVITY_STATUS_COMPLETED",
				"result": map[string]any{
					"signTransactionResult": map[string]any{
						"signedTransaction": hex.EncodeToString(signed),
					},
				},
			},
		})
	}))
	defer srv.Close()

	s, err := NewTurnkeySigner(TurnkeyConfig{
		BaseURL:          srv.URL,
		OrganizationID:   "org-test-123",
		SignerPublicKey:  solPubBase58,
		APIPrivateKeyHex: apiPrivHex,
		APIPublicKeyHex:  apiPubHex,
		HTTPClient:       srv.Client(),
		Now:              func() time.Time { return time.UnixMilli(1700000000000) },
	})
	if err != nil {
		t.Fatalf("NewTurnkeySigner: %v", err)
	}

	signed, err := s.SignTransaction(context.Background(), unsignedTx)
	if err != nil {
		t.Fatalf("SignTransaction: %v", err)
	}
	if gotPath != "/public/v1/submit/sign_transaction" {
		t.Fatalf("unexpected path %q", gotPath)
	}
	if err := VerifyStamp(gotStamp, gotBody, s.APIPublicKeyHex()); err != nil {
		t.Fatalf("VerifyStamp outside handler: %v", err)
	}
	if signed.ActivityID != "act-001" {
		t.Fatalf("expected activity id act-001, got %q", signed.ActivityID)
	}
	if !ed25519.Verify(solPub, unsignedTx[65:], signed.Signature[:]) {
		t.Fatalf("returned signature failed ed25519 verification")
	}
}

func TestTurnkeySigner_PolicyRefusalAndErrorMapping(t *testing.T) {
	solPub, _ := mustGenerateEd25519(t)
	foreignProgramPub, _ := mustGenerateEd25519(t)
	apiKey := mustGenerateP256(t)

	var solPubArr [32]byte
	copy(solPubArr[:], solPub)
	solPubBase58 := settlement.EncodePubkey(solPubArr)
	unsignedTx := buildSolanaTx(t, false, []ed25519.PublicKey{solPub}, []ed25519.PublicKey{foreignProgramPub}, []byte{0xff}, nil)

	cases := []struct {
		name       string
		statusCode int
		body       any
		wantErr    error
	}{
		{
			name:       "foreign program policy rejected via activity status",
			statusCode: http.StatusOK,
			body: map[string]any{
				"activity": map[string]any{
					"id":     "act-deny-1",
					"status": "ACTIVITY_STATUS_REJECTED",
					"failure": map[string]any{
						"message": "policy denied: foreign program not in allowlist",
					},
				},
			},
			wantErr: ErrRejected,
		},
		{
			name:       "policy denied via HTTP 403",
			statusCode: http.StatusForbidden,
			body:       map[string]any{"code": 7, "message": "policy denied foreign program"},
			wantErr:    ErrRejected,
		},
		{
			name:       "policy denied via HTTP 400",
			statusCode: http.StatusBadRequest,
			body:       map[string]any{"code": 3, "message": "invalid destination program"},
			wantErr:    ErrRejected,
		},
		{
			name:       "consensus needed requires approval",
			statusCode: http.StatusOK,
			body: map[string]any{
				"activity": map[string]any{
					"id":     "act-approve-1",
					"status": "ACTIVITY_STATUS_CONSENSUS_NEEDED",
				},
			},
			wantErr: ErrRequiresApproval,
		},
		{
			name:       "HTTP 503 maps to unresolved",
			statusCode: http.StatusServiceUnavailable,
			body:       map[string]any{"message": "upstream unavailable"},
			wantErr:    ErrUnresolved,
		},
		{
			name:       "HTTP 500 maps to unresolved",
			statusCode: http.StatusInternalServerError,
			body:       map[string]any{"message": "internal error"},
			wantErr:    ErrUnresolved,
		},
		{
			name:       "pending activity maps to unresolved",
			statusCode: http.StatusOK,
			body: map[string]any{
				"activity": map[string]any{
					"id":     "act-pend-1",
					"status": "ACTIVITY_STATUS_PENDING",
				},
			},
			wantErr: ErrUnresolved,
		},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
				w.Header().Set("Content-Type", "application/json")
				w.WriteHeader(tc.statusCode)
				_ = json.NewEncoder(w).Encode(tc.body)
			}))
			defer srv.Close()

			s, err := NewTurnkeySigner(TurnkeyConfig{
				BaseURL:         srv.URL,
				OrganizationID:  "org-test-123",
				SignerPublicKey: solPubBase58,
				APIPrivateKey:   apiKey,
				HTTPClient:      srv.Client(),
			})
			if err != nil {
				t.Fatalf("NewTurnkeySigner: %v", err)
			}

			_, err = s.SignTransaction(context.Background(), unsignedTx)
			if !errors.Is(err, tc.wantErr) {
				t.Fatalf("expected %v, got %v", tc.wantErr, err)
			}
		})
	}
}

func TestTurnkeySigner_TimeoutMapsToUnresolved(t *testing.T) {
	solPub, _ := mustGenerateEd25519(t)
	programPub, _ := mustGenerateEd25519(t)
	apiKey := mustGenerateP256(t)

	var solPubArr [32]byte
	copy(solPubArr[:], solPub)
	unsignedTx := buildSolanaTx(t, false, []ed25519.PublicKey{solPub}, []ed25519.PublicKey{programPub}, []byte{1}, nil)

	unblock := make(chan struct{})
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		select {
		case <-unblock:
		case <-r.Context().Done():
		}
	}))
	defer func() {
		close(unblock)
		srv.Close()
	}()

	client := srv.Client()
	client.Timeout = 50 * time.Millisecond

	s, err := NewTurnkeySigner(TurnkeyConfig{
		BaseURL:         srv.URL,
		OrganizationID:  "org-test-123",
		SignerPublicKey: settlement.EncodePubkey(solPubArr),
		APIPrivateKey:   apiKey,
		HTTPClient:      client,
	})
	if err != nil {
		t.Fatalf("NewTurnkeySigner: %v", err)
	}

	_, err = s.SignTransaction(context.Background(), unsignedTx)
	if !errors.Is(err, ErrUnresolved) {
		t.Fatalf("expected ErrUnresolved on timeout, got %v", err)
	}
}

func TestTurnkeySigner_RejectsTamperedOrInvalidSignedResponse(t *testing.T) {
	coPub, _ := mustGenerateEd25519(t)
	solPub, solPriv := mustGenerateEd25519(t)
	programPub, _ := mustGenerateEd25519(t)
	apiKey := mustGenerateP256(t)

	var solPubArr [32]byte
	copy(solPubArr[:], solPub)
	var coSig [64]byte
	coSig[0] = 0x55

	unsignedTx := buildSolanaTx(
		t,
		false,
		[]ed25519.PublicKey{coPub, solPub},
		[]ed25519.PublicKey{programPub},
		[]byte{10, 20, 30},
		map[int][64]byte{0: coSig},
	)

	cases := []struct {
		name      string
		buildResp func(raw []byte) []byte
	}{
		{
			name: "message bytes tampered and re-signed with valid signature",
			buildResp: func(raw []byte) []byte {
				tampered := make([]byte, len(raw))
				copy(tampered, raw)
				// Flip last instruction data byte and produce a valid signature for the tampered message.
				tampered[len(tampered)-1] ^= 0x01
				sig := ed25519.Sign(solPriv, tampered[129:])
				copy(tampered[65:129], sig)
				return tampered
			},
		},
		{
			name: "co-signer slot tampered",
			buildResp: func(raw []byte) []byte {
				tampered := make([]byte, len(raw))
				copy(tampered, raw)
				tampered[1] ^= 0xff // mutate slot 0 co-signer signature
				sig := ed25519.Sign(solPriv, tampered[129:])
				copy(tampered[65:129], sig)
				return tampered
			},
		},
		{
			name: "invalid ed25519 signature",
			buildResp: func(raw []byte) []byte {
				bad := make([]byte, len(raw))
				copy(bad, raw)
				sig := ed25519.Sign(solPriv, bad[129:])
				sig[0] ^= 0xff
				copy(bad[65:129], sig)
				return bad
			},
		},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
				var req turnkeySignTransactionRequest
				_ = json.NewDecoder(r.Body).Decode(&req)
				raw, _ := hex.DecodeString(req.Parameters.UnsignedTransaction)
				respTx := tc.buildResp(raw)

				w.Header().Set("Content-Type", "application/json")
				_ = json.NewEncoder(w).Encode(map[string]any{
					"activity": map[string]any{
						"id":     "act-tamper",
						"status": "ACTIVITY_STATUS_COMPLETED",
						"result": map[string]any{
							"signTransactionResult": map[string]any{
								"signedTransaction": hex.EncodeToString(respTx),
							},
						},
					},
				})
			}))
			defer srv.Close()

			s, err := NewTurnkeySigner(TurnkeyConfig{
				BaseURL:         srv.URL,
				OrganizationID:  "org-test-123",
				SignerPublicKey: settlement.EncodePubkey(solPubArr),
				APIPrivateKey:   apiKey,
				HTTPClient:      srv.Client(),
			})
			if err != nil {
				t.Fatalf("NewTurnkeySigner: %v", err)
			}

			_, err = s.SignTransaction(context.Background(), unsignedTx)
			if !errors.Is(err, ErrInvalidResponse) {
				t.Fatalf("expected ErrInvalidResponse, got %v", err)
			}
		})
	}
}

func TestTurnkeySigner_RejectsInvalidConfig(t *testing.T) {
	solPub, _ := mustGenerateEd25519(t)
	var solPubArr [32]byte
	copy(solPubArr[:], solPub)
	solPubBase58 := settlement.EncodePubkey(solPubArr)
	apiKey := mustGenerateP256(t)

	cases := []struct {
		name string
		cfg  TurnkeyConfig
	}{
		{
			name: "missing organizationId",
			cfg:  TurnkeyConfig{SignerPublicKey: solPubBase58, APIPrivateKey: apiKey},
		},
		{
			name: "invalid signerPublicKey",
			cfg:  TurnkeyConfig{OrganizationID: "org-1", SignerPublicKey: "not-base58!!!", APIPrivateKey: apiKey},
		},
		{
			name: "missing API private key",
			cfg:  TurnkeyConfig{OrganizationID: "org-1", SignerPublicKey: solPubBase58},
		},
		{
			name: "mismatched API public key hex",
			cfg: TurnkeyConfig{
				OrganizationID:  "org-1",
				SignerPublicKey: solPubBase58,
				APIPrivateKey:   apiKey,
				APIPublicKeyHex: "02" + "0000000000000000000000000000000000000000000000000000000000000001",
			},
		},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			_, err := NewTurnkeySigner(tc.cfg)
			if !errors.Is(err, ErrInvalidConfig) {
				t.Fatalf("expected ErrInvalidConfig, got %v", err)
			}
		})
	}
}
