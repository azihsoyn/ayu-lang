// The batch benchmarks (csvcheck, topk), each written plainly and, as
// csvcheck_par and topk_par, split by hand over the machine's cores: what an
// automatic parallelization (SPEC §9.1) would do for the plain Ayu program.
package main

import (
	"math"
	"runtime"
	"strconv"
	"strings"
	"sync"
)

func checkRow(row string) int64 {
	fields := strings.Split(row, ",")
	if len(fields) != 4 {
		return -1
	}
	id, err1 := strconv.ParseInt(fields[0], 10, 64)
	age, err2 := strconv.ParseInt(fields[2], 10, 64)
	if err1 != nil || err2 != nil {
		return -4
	}
	if age < 0 || age > 150 {
		return -2
	}
	if !strings.Contains(fields[3], "@") {
		return -3
	}
	return id%1000 + age
}

func csvRows() []string {
	rows := make([]string, 0, 100_000)
	var row []byte
	x := seed
	for i := 0; i < 100_000; i++ {
		x = (x*1103515245 + 12345) % 2147483648
		row = strconv.AppendInt(row[:0], int64(i), 10)
		row = append(row, ",n"...)
		row = strconv.AppendInt(row, x%1000, 10)
		row = append(row, ',')
		if x%13 != 0 && x%17 == 0 {
			row = append(row, 'x')
		}
		row = strconv.AppendInt(row, x%200, 10)
		if x%13 != 0 {
			row = append(row, ",user"...)
			row = strconv.AppendInt(row, int64(i), 10)
			if x%7 == 0 {
				row = append(row, ".example.com"...)
			} else {
				row = append(row, "@example.com"...)
			}
		}
		rows = append(rows, string(row))
	}
	return rows
}

func csvTotal(checked []int64) int64 {
	var total, errs int64
	for position, c := range checked {
		if c < 0 {
			errs++
			total += int64(position) * -c
		} else {
			total += c
		}
	}
	return total*10 + errs
}

func csvcheck() int64 {
	rows := csvRows()
	checked := make([]int64, len(rows))
	for i, r := range rows {
		checked[i] = checkRow(r)
	}
	return csvTotal(checked)
}

func csvcheckPar() int64 {
	rows := csvRows()
	checked := make([]int64, len(rows))
	parallelFor(len(rows), func(i int) { checked[i] = checkRow(rows[i]) })
	return csvTotal(checked)
}

// parallelFor runs f(0) to f(n-1) in one chunk per core.
func parallelFor(n int, f func(int)) {
	workers := runtime.GOMAXPROCS(0)
	chunk := (n + workers - 1) / workers
	var wg sync.WaitGroup
	for from := 0; from < n; from += chunk {
		to := min(from+chunk, n)
		wg.Add(1)
		go func() {
			defer wg.Done()
			for i := from; i < to; i++ {
				f(i)
			}
		}()
	}
	wg.Wait()
}

// The vectors, and a generator for the queries that follow them.
func topkInput() ([]float64, func() float64) {
	x := seed
	next := func() float64 {
		x = (x*1103515245 + 12345) % 2147483648
		return float64(x%2001-1000) / 1000.0
	}
	vs := make([]float64, 3_200_000)
	for k := range vs {
		vs[k] = next()
	}
	return vs, next
}

func query(next func() float64) ([]float64, float64) {
	q := make([]float64, 64)
	qq := 0.0
	for j := range q {
		q[j] = next()
		qq = qq + float64(q[j]*q[j]) // a conversion: no fused multiply-add, as in Ayu
	}
	return q, math.Sqrt(qq)
}

func cosine(q []float64, qn float64, vs []float64, i int) float64 {
	dot, norm := 0.0, 0.0
	base := i * 64
	for j := 0; j < 64; j++ {
		v := vs[base+j]
		dot = dot + float64(q[j]*v)
		norm = norm + float64(v*v)
	}
	return dot / float64(qn*math.Sqrt(norm))
}

func best(scores []float64) int64 {
	top := make([]int, 0, 11)
	for i, s := range scores {
		if len(top) < 10 || s > scores[top[len(top)-1]] {
			if len(top) == 10 {
				top = top[:9]
			}
			top = append(top, i)
			j := len(top) - 1
			for j > 0 && scores[top[j-1]] < s {
				top[j] = top[j-1]
				j--
			}
			top[j] = i
		}
	}
	var total int64
	for _, t := range top {
		total = total*7 + int64(t) + int64(scores[t]*1_000_000.0)
	}
	return total
}

func topkWith(par bool) int64 {
	vs, next := topkInput()
	var total int64
	for round := int64(0); round < 8; round++ {
		q, qn := query(next)
		scores := make([]float64, 50_000)
		if par {
			parallelFor(len(scores), func(i int) { scores[i] = cosine(q, qn, vs, i) })
		} else {
			for i := range scores {
				scores[i] = cosine(q, qn, vs, i)
			}
		}
		total += best(scores) * (round + 1)
	}
	return total
}

func topk() int64    { return topkWith(false) }
func topkPar() int64 { return topkWith(true) }
