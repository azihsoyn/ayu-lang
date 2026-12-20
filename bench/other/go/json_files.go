package main

import (
	"encoding/json/v2"
	"os"
	"path/filepath"
)

// The files of bench/data (fetch.sh fetches them), read with encoding/json/v2
// into `any` as programs/json_value.ayu reads them into json.Value, and
// counted the same way. A file not fetched is left out.
var jsonFiles = []struct{ name, file string }{
	{"json_twitter", "twitter.json"},
	{"json_citm", "citm_catalog.json"},
	{"json_canada", "canada.json"},
	{"json_github", "github_events.json"},
	{"json_gsoc", "gsoc-2018.json"},
	{"json_marine", "marine_ik.json"},
	{"json_instruments", "instruments.json"},
	{"json_random", "random.json"},
	{"json_fhir", "synthea_fhir.json"},
	{"json_gosource", "golang_source.json"},
	{"json_unicode", "string_unicode.json"},
}

func countValue(v any) int64 {
	switch x := v.(type) {
	case string:
		return 1 + int64(len(x))
	case []any:
		n := int64(1)
		for _, e := range x {
			n += countValue(e)
		}
		return n
	case map[string]any:
		n := int64(1)
		for k, e := range x {
			n += int64(len(k)) + countValue(e)
		}
		return n
	default:
		return 1
	}
}

func jsonValue(text []byte) int64 {
	rounds := 20_000_000/len(text) + 1
	var total int64
	for r := 0; r < rounds; r++ {
		var v any
		if err := json.Unmarshal(text, &v); err != nil {
			total--
			continue
		}
		total += countValue(v)
	}
	return total
}

func init() {
	for _, f := range jsonFiles {
		text, err := os.ReadFile(filepath.Join("..", "..", "data", f.file))
		if err != nil || len(text) == 0 {
			continue
		}
		benches = append(benches, struct {
			name string
			run  func() int64
		}{f.name, func() int64 { return jsonValue(text) }})
	}
}
