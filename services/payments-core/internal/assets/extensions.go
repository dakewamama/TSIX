package assets

import "fmt"

// ExtensionType names a Token-2022 mint extension.
type ExtensionType string

const (
	ExtMetadataPointer               ExtensionType = "metadataPointer"
	ExtTokenMetadata                 ExtensionType = "tokenMetadata"
	ExtImmutableOwner                ExtensionType = "immutableOwner"
	ExtTransferFeeConfig             ExtensionType = "transferFeeConfig"
	ExtPermanentDelegate             ExtensionType = "permanentDelegate"
	ExtTransferHook                  ExtensionType = "transferHook"
	ExtConfidentialTransferMint      ExtensionType = "confidentialTransferMint"
	ExtConfidentialTransferFeeConfig ExtensionType = "confidentialTransferFeeConfig"
	ExtMintCloseAuthority            ExtensionType = "mintCloseAuthority"
	ExtDefaultAccountState           ExtensionType = "defaultAccountState"
	ExtNonTransferable               ExtensionType = "nonTransferable"
)

// MintExtension describes a single Token-2022 extension observed on a mint account.
type MintExtension struct {
	Type                   ExtensionType
	TransferFeeBasisPoints uint16
	MaximumFee             uint64
	HookProgramID          string
	Delegate               string
	AutoApproveNewAccounts bool
}

// MintObservation captures the on-chain mint state inspected before executing
// a TransferChecked instruction.
type MintObservation struct {
	Mint         string
	TokenProgram string
	Decimals     uint8
	Extensions   []MintExtension
}

// ValidateMintExtensions enforces fail-closed Token-2022 extension safety along with
// TransferChecked decimals and token program parity.
//
// Classic SPL Token mints must report zero extensions. Token-2022 mints permit safe
// metadata and immutable-owner extensions plus zero-fee TransferFeeConfig, and refuse
// non-zero transfer fees, PermanentDelegate, TransferHook, ConfidentialTransferMint,
// and any unknown or unsupported extension.
func ValidateMintExtensions(asset Asset, obs MintObservation) error {
	if err := asset.Validate(); err != nil {
		return err
	}
	if obs.Mint != asset.Mint {
		return fmt.Errorf("%w: observed mint %q does not match %q", ErrInvalidMint, obs.Mint, asset.Mint)
	}
	if err := ValidateTokenProgram(obs.TokenProgram); err != nil {
		return err
	}
	if obs.TokenProgram != asset.TokenProgram {
		return fmt.Errorf("%w: observed %s, expected %s", ErrTokenProgramMismatch, obs.TokenProgram, asset.TokenProgram)
	}
	if obs.Decimals != asset.Decimals {
		return fmt.Errorf("%w: observed %d, expected %d", ErrDecimalsMismatch, obs.Decimals, asset.Decimals)
	}

	if asset.TokenProgram == TokenProgramID {
		if len(obs.Extensions) > 0 {
			return fmt.Errorf("%w: classic SPL Token mint %s cannot carry extensions", ErrUnsupportedExtension, asset.Mint)
		}
		return nil
	}

	for _, ext := range obs.Extensions {
		switch ext.Type {
		case ExtMetadataPointer, ExtTokenMetadata, ExtImmutableOwner:
			continue
		case ExtTransferFeeConfig:
			if ext.TransferFeeBasisPoints != 0 || ext.MaximumFee != 0 {
				return fmt.Errorf(
					"%w: %w: bps=%d maxFee=%d",
					ErrHazardousExtension,
					ErrNonZeroTransferFee,
					ext.TransferFeeBasisPoints,
					ext.MaximumFee,
				)
			}
		case ExtPermanentDelegate:
			return fmt.Errorf("%w: %s", ErrHazardousExtension, ext.Type)
		case ExtTransferHook:
			return fmt.Errorf("%w: %s (programId=%q)", ErrHazardousExtension, ext.Type, ext.HookProgramID)
		case ExtConfidentialTransferMint:
			return fmt.Errorf("%w: %s", ErrHazardousExtension, ext.Type)
		default:
			return fmt.Errorf("%w: %q", ErrUnsupportedExtension, ext.Type)
		}
	}

	return nil
}
