package main

import "encoding/json/v2"

// The orders of programs/json_read.ayu and json_write.ayu, read and written
// with encoding/json/v2, which Go 1.25 and later have with GOEXPERIMENT=jsonv2.
type order struct {
	ID       int64  `json:"id"`
	Customer string `json:"customer"`
	Status   int64  `json:"status"`
	Amount   int64  `json:"amount"`
	Day      int64  `json:"day"`
}

var (
	orderCount int64 = 10_000
	orderSeed  int64 = 42
)

var orderWords = []string{"pretty", "large", "big", "small", "tall", "short", "long", "handsome", "plain", "quaint", "clean", "elegant", "easy", "angry", "crazy", "helpful", "mushy", "odd", "unsightly", "adorable", "table", "chair", "house", "desk", "car", "pony", "cookie", "burger", "pizza", "mouse"}

func orders(n int64) []order {
	out := make([]order, 0, n)
	x := orderSeed
	for i := int64(0); i < n; i++ {
		x = (x*1103515245 + 12345) % 2147483648
		customer := orderWords[x%30] + " " + orderWords[x/30%30]
		out = append(out, order{i, customer, x % 4, 100 + x%99900, x % 365})
	}
	return out
}

func jsonRead() int64 {
	text, _ := json.Marshal(orders(orderCount))
	var total int64
	for range 10 {
		var all []order
		if err := json.Unmarshal(text, &all); err != nil {
			total--
			continue
		}
		for _, o := range all {
			total += o.Amount + o.Day + int64(len(o.Customer))
		}
	}
	return total
}

func jsonWrite() int64 {
	all := orders(orderCount)
	var total int64
	for range 10 {
		text, _ := json.Marshal(all)
		total += int64(len(text))
	}
	return total
}
