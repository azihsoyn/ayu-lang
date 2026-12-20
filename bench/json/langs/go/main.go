// The JSON benchmarks in Go. Prints `name result ns ns ...` for each, the time
// of each run.
//
//	go run . [--runs N] [name...]
package main

import (
	"fmt"
	"os"
	"slices"
	"strconv"
	"time"
)

// json_files.go adds the files that are there.
var benches = []struct {
	name string
	run  func() int64
}{
	{"json_read", jsonRead},
	{"json_write", jsonWrite},
}

func main() {
	runs := 5
	var only []string
	args := os.Args[1:]
	for i := 0; i < len(args); i++ {
		if args[i] == "--runs" && i+1 < len(args) {
			i++
			runs, _ = strconv.Atoi(args[i])
		} else {
			only = append(only, args[i])
		}
	}
	for _, b := range benches {
		if len(only) > 0 && !slices.Contains(only, b.name) {
			continue
		}
		var line []byte
		var result int64
		for range max(runs, 1) {
			start := time.Now()
			result = b.run()
			line = append(line, ' ')
			line = strconv.AppendInt(line, time.Since(start).Nanoseconds(), 10)
		}
		fmt.Printf("%s %d%s\n", b.name, result, line)
	}
}
