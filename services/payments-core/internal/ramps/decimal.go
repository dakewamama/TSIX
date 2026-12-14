package ramps

import (
	"fmt"
	"math/bits"
	"strconv"
	"strings"
)

// FormatBaseUnits formats an integer base-unit amount into an exact decimal
// string with the given number of fractional digits without using floats.
func FormatBaseUnits(amount uint64, decimals uint8) string {
	digits := strconv.FormatUint(amount, 10)
	if decimals == 0 {
		return digits
	}

	d := int(decimals)
	if len(digits) <= d {
		return "0." + strings.Repeat("0", d-len(digits)) + digits
	}

	split := len(digits) - d
	return digits[:split] + "." + digits[split:]
}

// formatCircleDecimal formats an integer base-unit amount for Circle Mint JSON
// payloads, preserving full exact precision while keeping at least 2 decimal
// places (e.g. 100_000_000 with 6 decimals -> "100.00", 100_123_456 -> "100.123456").
func formatCircleDecimal(amount uint64, decimals uint8) string {
	formatted := FormatBaseUnits(amount, decimals)
	if decimals <= 2 {
		if decimals == 0 {
			return formatted + ".00"
		}
		if decimals == 1 {
			return formatted + "0"
		}
		return formatted
	}

	dotIdx := strings.IndexByte(formatted, '.')
	if dotIdx < 0 {
		return formatted
	}
	intPart := formatted[:dotIdx]
	fracPart := formatted[dotIdx+1:]
	for len(fracPart) > 2 && fracPart[len(fracPart)-1] == '0' {
		fracPart = fracPart[:len(fracPart)-1]
	}
	return intPart + "." + fracPart
}

// ParseBaseUnits parses an exact non-negative decimal string into integer base
// units for the given precision without using floats. Rejects negative values,
// whitespace, non-digits, precision exceeding decimals, and uint64 overflow.
func ParseBaseUnits(decimalStr string, decimals uint8) (uint64, error) {
	if decimalStr == "" {
		return 0, fmt.Errorf("%w: empty decimal string", ErrInvalidAmount)
	}
	if decimals > 18 {
		return 0, fmt.Errorf("%w: decimals %d exceeds max 18", ErrInvalidAmount, decimals)
	}

	dotIdx := strings.IndexByte(decimalStr, '.')
	var intPart, fracPart string
	if dotIdx < 0 {
		intPart = decimalStr
	} else {
		intPart = decimalStr[:dotIdx]
		fracPart = decimalStr[dotIdx+1:]
		if strings.IndexByte(fracPart, '.') >= 0 {
			return 0, fmt.Errorf("%w: multiple decimal points in %q", ErrInvalidAmount, decimalStr)
		}
		if fracPart == "" {
			return 0, fmt.Errorf("%w: trailing decimal point in %q", ErrInvalidAmount, decimalStr)
		}
	}

	if intPart == "" {
		return 0, fmt.Errorf("%w: missing integer part in %q", ErrInvalidAmount, decimalStr)
	}
	if len(fracPart) > int(decimals) {
		return 0, fmt.Errorf("%w: %q exceeds %d decimal places", ErrInvalidAmount, decimalStr, decimals)
	}

	var total uint64
	for i := 0; i < len(intPart); i++ {
		c := intPart[i]
		if c < '0' || c > '9' {
			return 0, fmt.Errorf("%w: invalid character in %q", ErrInvalidAmount, decimalStr)
		}
		next, ok := mulAddUint64(total, 10, uint64(c-'0'))
		if !ok {
			return 0, fmt.Errorf("%w: %q overflows uint64", ErrInvalidAmount, decimalStr)
		}
		total = next
	}

	for i := 0; i < int(decimals); i++ {
		var digit uint64
		if i < len(fracPart) {
			c := fracPart[i]
			if c < '0' || c > '9' {
				return 0, fmt.Errorf("%w: invalid character in %q", ErrInvalidAmount, decimalStr)
			}
			digit = uint64(c - '0')
		}
		next, ok := mulAddUint64(total, 10, digit)
		if !ok {
			return 0, fmt.Errorf("%w: %q overflows uint64", ErrInvalidAmount, decimalStr)
		}
		total = next
	}

	return total, nil
}

func mulAddUint64(v, mul, add uint64) (uint64, bool) {
	hi, lo := bits.Mul64(v, mul)
	if hi != 0 {
		return 0, false
	}
	sum, carry := bits.Add64(lo, add, 0)
	if carry != 0 {
		return 0, false
	}
	return sum, true
}
