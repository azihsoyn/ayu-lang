// The benchmarks in idiomatic Go: the same algorithms, and the same results,
// as the programs in ../../programs. Prints `name result ms` for each, the
// median of the runs.
//
//	GOEXPERIMENT=jsonv2 go run . [--runs N] [name...]
package main

import (
	"errors"
	"fmt"
	"os"
	"slices"
	"strconv"
	"strings"
	"time"
)

// Inputs come through variables the compiler cannot see through, so that it
// does not compute a result ahead of time.
var (
	fibN       int64 = 38
	collatzEnd int64 = 1_000_000
	listRounds int64 = 20
	sieveN           = 2_000_000
	treeMax          = 20
	seed       int64 = 12345
	stringRuns       = 1000
	resultRuns int64 = 1_000_000
)

func fibRec(n int64) int64 {
	if n < 2 {
		return n
	}
	return fibRec(n-1) + fibRec(n-2)
}

func fib() int64 { return fibRec(fibN) }

func steps(start int64) int64 {
	n := start
	var count int64
	for n != 1 {
		if n%2 == 0 {
			n /= 2
		} else {
			n = 3*n + 1
		}
		count++
	}
	return count
}

func collatz() int64 {
	var best, at int64
	for i := int64(1); i < collatzEnd; i++ {
		if s := steps(i); s > best {
			best, at = s, i
		}
	}
	return at*1000 + best
}

// A linked list as Ayu's `List` is one: a cell for each element.
type cell struct {
	value int64
	next  *cell
}

// On linked lists, as the Ayu program is: one made of 100,000 numbers, mapped
// and filtered in its own cells (what Ayu does with a list nobody else
// holds), and a reversed copy of the result folded.
func lists() int64 {
	var total int64
	for round := int64(0); round < listRounds; round++ {
		var xs *cell
		for value := int64(99_999); value >= 0; value-- {
			xs = &cell{value, xs}
		}
		for at := xs; at != nil; at = at.next {
			at.value = at.value*3 + round
		}
		ys := xs
		for at := &ys; *at != nil; {
			if (*at).value%2 == 0 {
				at = &(*at).next
			} else {
				*at = (*at).next
			}
		}
		var reversed *cell
		for at := ys; at != nil; at = at.next {
			reversed = &cell{at.value, reversed}
		}
		var folded int64
		for at := reversed; at != nil; at = at.next {
			folded += at.value % 1000
		}
		var length int64
		for at := ys; at != nil; at = at.next {
			length++
		}
		total += folded + length
	}
	return total
}

// `lists` with the slices kept: one built by `append`, one mapped from it, one
// of what is kept of that, read from the end.
func arrays() int64 {
	var total int64
	for round := int64(0); round < listRounds; round++ {
		var xs []int64
		for i := int64(0); i < 100_000; i++ {
			xs = append(xs, i)
		}
		mapped := make([]int64, len(xs))
		for i, x := range xs {
			mapped[i] = x*3 + round
		}
		var ys []int64
		for _, x := range mapped {
			if x%2 == 0 {
				ys = append(ys, x)
			}
		}
		var folded int64
		for j := len(ys) - 1; j >= 0; j-- {
			folded += ys[j] % 1000
		}
		total += folded + int64(len(ys))
	}
	return total
}

func sieve() int64 {
	n := sieveN
	composite := make([]bool, n+1)
	for i := 2; i*i <= n; i++ {
		if !composite[i] {
			for j := i * i; j <= n; j += i {
				composite[j] = true
			}
		}
	}
	counts := make([]int64, 0, n+1)
	var seen int64
	for k, c := range composite {
		if k >= 2 && !c {
			seen++
		}
		counts = append(counts, seen)
	}
	return counts[n] + counts[n/2] + int64(len(counts))
}

// A leaf is nil.
type tree struct{ left, right *tree }

func makeTree(depth int) *tree {
	if depth == 0 {
		return nil
	}
	return &tree{makeTree(depth - 1), makeTree(depth - 1)}
}

func (t *tree) count() int64 {
	if t == nil {
		return 1
	}
	return 1 + t.left.count() + t.right.count()
}

func trees() int64 {
	max := treeMax
	longLived := makeTree(max)
	var total int64
	for depth := 4; depth <= max; depth += 2 {
		for i := 0; i < 1<<(max-depth); i++ {
			total += makeTree(depth).count()
		}
	}
	return total + longLived.count()
}

func maps() int64 {
	m := map[int64]int64{}
	x := seed
	for i := int64(0); i < 100_000; i++ {
		x = (x*1_103_515_245 + 12345) % 2_147_483_648
		m[x%50_000] = i
	}
	var hits, sum int64
	for k := int64(0); k < 100_000; k++ {
		if v, ok := m[k]; ok {
			hits++
			sum += v % 7
		}
	}
	return int64(len(m))*1_000_000 + hits*10 + sum%10
}

func stringsBench() int64 {
	total := 0
	for round := 0; round < stringRuns; round++ {
		var line []byte
		for i := 0; i < 200; i++ {
			line = append(line, 'w')
			line = strconv.AppendInt(line, int64(i*round), 10)
			line = append(line, ',')
		}
		text := string(line)
		parts, lens := 0, 0
		for p := range strings.SplitSeq(text, ",") {
			parts++
			lens += len(p)
		}
		total += len(text) + parts + lens
	}
	return int64(total)
}

func words() int64 {
	words := make([]string, 0, 50_000)
	x := seed
	for i := 0; i < 50_000; i++ {
		x = (x*1_103_515_245 + 12345) % 2_147_483_648
		words = append(words, "w"+strconv.FormatInt(x%2000, 10))
	}
	slices.Reverse(words)
	text := strings.Join(words, " ")
	counts := map[string]int64{}
	for w := range strings.SplitSeq(text, " ") {
		counts[w]++
	}
	keys := make([]string, 0, len(counts))
	for k := range counts {
		keys = append(keys, k)
	}
	// The report lists the words in order, as Ayu's and Rust's maps do.
	slices.Sort(keys)
	var report []byte
	for i, k := range keys {
		if i > 0 {
			report = append(report, ',')
		}
		report = append(report, k...)
		report = append(report, '=')
		report = strconv.AppendInt(report, counts[k], 10)
	}
	var most int64
	for _, n := range counts {
		most = max(most, n)
	}
	return int64(len(text)+len(counts)*1000+len(report)) + most
}

var errNotADigit = errors.New("not a digit")

func digit(d int64) (int64, error) {
	if d >= 0 && d <= 9 {
		return d, nil
	}
	return 0, errNotADigit
}

func pair(a, b int64) (int64, error) {
	x, err := digit(a)
	if err != nil {
		return 0, err
	}
	y, err := digit(b)
	if err != nil {
		return 0, err
	}
	return x*10 + y, nil
}

func quad(i int64) (int64, error) {
	hi, err := pair(i%10, i/10%10)
	if err != nil {
		return 0, err
	}
	last := i / 1000 % 10
	if i%1000 == 999 {
		last = 10
	}
	lo, err := pair(i/100%10, last)
	if err != nil {
		return 0, err
	}
	return hi*100 + lo, nil
}

func results() int64 {
	var total, errs int64
	for i := int64(0); i < resultRuns; i++ {
		if n, err := quad(i); err == nil {
			total += n
		} else {
			errs++
		}
	}
	return total*10 + errs
}

var benches = []struct {
	name string
	run  func() int64
}{
	{"fib", fib},
	{"collatz", collatz},
	{"lists", lists},
	{"arrays", arrays},
	{"sieve", sieve},
	{"trees", trees},
	{"maps", maps},
	{"strings", stringsBench},
	{"words", words},
	{"results", results},
	{"csvcheck", csvcheck},
	{"topk", topk},
	{"csvcheck_par", csvcheckPar},
	{"topk_par", topkPar},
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
		// `topk` asks for `topk_par` too.
		if len(only) > 0 && !slices.Contains(only, strings.TrimSuffix(b.name, "_par")) {
			continue
		}
		times := make([]time.Duration, max(runs, 1))
		var result int64
		for i := range times {
			start := time.Now()
			result = b.run()
			times[i] = time.Since(start)
		}
		slices.Sort(times)
		median := times[len(times)/2]
		fmt.Printf("%s %d %.3f\n", b.name, result, float64(median.Nanoseconds())/1e6)
	}
}
