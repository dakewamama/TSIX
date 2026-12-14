package intents

import (
	"errors"
	"testing"
	"time"
)

func TestParseAmountAcceptsOnlyCanonicalU64BaseUnits(t *testing.T) {
	for _, tc := range []struct {
		amount string
		units  uint64
		field  string
	}{
		{"1", 1, ""},
		{"42", 42, ""},
		{"18446744073709551615", 18446744073709551615, ""},
		{"18446744073709551616", 0, "amount"},
		{"99999999999999999999", 0, "amount"},
		{"0", 0, "amount"},
		{"00", 0, "amount"},
		{"-1", 0, "amount"},
		{"+1", 0, "amount"},
		{"01", 0, "amount"},
		{"1.0", 0, "amount"},
		{"1e3", 0, "amount"},
		{" 1", 0, "amount"},
		{"1_000", 0, "amount"},
		{"١", 0, "amount"},
		{"", 0, "amount"},
	} {
		units, err := ParseAmount(tc.amount)
		var invalid *InvalidTermsError
		if tc.field == "" {
			if err != nil || units != tc.units {
				t.Fatalf("ParseAmount(%q) = %d, %v; want %d", tc.amount, units, err, tc.units)
			}
			continue
		}
		if !errors.As(err, &invalid) || invalid.Field != tc.field || units != 0 {
			t.Fatalf("ParseAmount(%q) = %d, %v; want an invalid %s", tc.amount, units, err, tc.field)
		}
	}
}

func TestNewIDIsVersion7AndTimeOrdered(t *testing.T) {
	at := time.Date(2026, 12, 10, 0, 0, 0, 0, time.UTC)
	first, err := newID(at)
	if err != nil {
		t.Fatal(err)
	}
	second, err := newID(at.Add(time.Millisecond))
	if err != nil {
		t.Fatal(err)
	}
	text := first.String()
	if text[14] != '7' || !(text[19] == '8' || text[19] == '9' || text[19] == 'a' || text[19] == 'b') {
		t.Fatalf("%s is not an RFC 9562 version 7 UUID", text)
	}
	if text[:13] != "01a25d3f-ec00" {
		t.Fatalf("%s does not encode the creation millisecond", text)
	}
	if second.String() <= text {
		t.Fatalf("%s does not sort after %s", second.String(), text)
	}
}
