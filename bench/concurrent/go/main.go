// The workloads of ../tasks.ayu with goroutines. Tasks that are joined are
// goroutines in a sync.WaitGroup, each writing its result to its own slot.
package main

import (
	"fmt"
	"sync"
	"time"
)

func fib(n int64) int64 {
	if n < 2 {
		return n
	}
	return fib(n-1) + fib(n-2)
}

func pong(ping, back chan int64, rounds int) {
	for i := 0; i < rounds; i++ {
		back <- <-ping + 1
	}
}

func pair(rounds int) int64 {
	ping := make(chan int64)
	back := make(chan int64)
	go pong(ping, back, rounds)
	var v int64
	for i := 0; i < rounds; i++ {
		ping <- v
		v = <-back
	}
	return v
}

// Starts `n` goroutines, each running `f(i)`, waits for them all and adds
// up what they return.
func all(n int, f func(i int) int64) int64 {
	results := make([]int64, n)
	var wg sync.WaitGroup
	for i := range results {
		wg.Go(func() { results[i] = f(i) })
	}
	wg.Wait()
	var total int64
	for _, r := range results {
		total += r
	}
	return total
}

func pingpong(pairs, rounds int) int64 {
	return all(pairs, func(int) int64 { return pair(rounds) })
}

func spawnJoin(n int) int64 {
	return all(n, func(i int) int64 { return int64(i) + 1 })
}

func pipeline(workers int, n int64) int64 {
	jobs := make(chan int64, 64)
	go func() {
		for i := int64(0); i < n; i++ {
			jobs <- i
		}
		close(jobs)
	}()
	return all(workers, func(int) int64 {
		var sum int64
		for v := range jobs {
			sum += v % 7
		}
		return sum
	})
}

func parallel(tasks int, n int64) int64 {
	return all(tasks, func(int) int64 { return fib(n) })
}

func report(name string, start time.Time, v int64) {
	fmt.Println(name, v, time.Since(start).Microseconds())
}

func main() {
	for round := 0; round < 5; round++ {
		a := time.Now()
		report("pingpong", a, pingpong(100, 1000))
		b := time.Now()
		report("spawn", b, spawnJoin(10000))
		c := time.Now()
		report("pipeline", c, pipeline(4, 200000))
		d := time.Now()
		report("parallel", d, parallel(8, 35))
	}
}
