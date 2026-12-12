// The server of ../main.ayu in Go, with net/http and encoding/json:
// the same routes, the same users and the same responses.
//
//	go build -o server . && ./server 8080
package main

import (
	"encoding/json"
	"fmt"
	"net/http"
	"os"
	"strconv"
)

type User struct {
	ID     int      `json:"id"`
	Name   string   `json:"name"`
	Email  string   `json:"email"`
	Role   string   `json:"role"`
	Active bool     `json:"active"`
	Tags   []string `json:"tags"`
}

type Page struct {
	Total  int    `json:"total"`
	Offset int    `json:"offset"`
	Users  []User `json:"users"`
}

type Item struct {
	SKU            string `json:"sku"`
	Quantity       int    `json:"quantity"`
	UnitPriceCents int    `json:"unit_price_cents"`
}

type Order struct {
	CustomerID int    `json:"customer_id"`
	Items      []Item `json:"items"`
}

type Line struct {
	SKU        string `json:"sku"`
	Quantity   int    `json:"quantity"`
	TotalCents int    `json:"total_cents"`
}

type Receipt struct {
	CustomerID    int    `json:"customer_id"`
	Lines         []Line `json:"lines"`
	SubtotalCents int    `json:"subtotal_cents"`
	TaxCents      int    `json:"tax_cents"`
	TotalCents    int    `json:"total_cents"`
}

var roles = []string{"admin", "member", "viewer"}

func users() []User {
	all := make([]User, 0, 1000)
	for i := 1; i <= 1000; i++ {
		tags := []string{fmt.Sprintf("team-%d", i%7)}
		if i%5 == 0 {
			tags = append(tags, "billing")
		}
		all = append(all, User{
			ID:     i,
			Name:   fmt.Sprintf("User %d", i),
			Email:  fmt.Sprintf("user%d@example.com", i),
			Role:   roles[i%3],
			Active: i%4 != 0,
			Tags:   tags,
		})
	}
	return all
}

func text(w http.ResponseWriter, status int, body string) {
	w.Header().Set("Content-Type", "text/plain; charset=utf-8")
	w.WriteHeader(status)
	w.Write([]byte(body))
}

func writeJSON(w http.ResponseWriter, status int, x any) {
	body, err := json.Marshal(x)
	if err != nil {
		text(w, 500, "cannot write\n")
		return
	}
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(status)
	w.Write(body)
}

func intParam(r *http.Request, name string, otherwise int) (int, bool) {
	v := r.URL.Query().Get(name)
	if v == "" {
		return otherwise, true
	}
	n, err := strconv.Atoi(v)
	return n, err == nil
}

func list(all []User) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		limit, ok1 := intParam(r, "limit", 20)
		offset, ok2 := intParam(r, "offset", 0)
		if !ok1 || !ok2 {
			text(w, 400, "bad query\n")
			return
		}
		if limit < 1 || limit > 100 || offset < 0 {
			text(w, 400, "limit is 1 to 100, offset 0 or more\n")
			return
		}
		matching := all
		if role := r.URL.Query().Get("role"); role != "" {
			matching = nil
			for _, u := range all {
				if u.Role == role {
					matching = append(matching, u)
				}
			}
		}
		end := min(offset+limit, len(matching))
		page := []User{}
		if offset < end {
			page = matching[offset:end]
		}
		writeJSON(w, 200, Page{Total: len(matching), Offset: offset, Users: page})
	}
}

func one(all []User) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		id, err := strconv.Atoi(r.PathValue("id"))
		if err != nil || id < 1 || id > len(all) {
			text(w, 404, "no such user\n")
			return
		}
		writeJSON(w, 200, all[id-1])
	}
}

func order(w http.ResponseWriter, r *http.Request) {
	var o Order
	if err := json.NewDecoder(http.MaxBytesReader(w, r.Body, 1<<20)).Decode(&o); err != nil {
		text(w, 400, "bad order\n")
		return
	}
	if len(o.Items) == 0 || len(o.Items) > 100 {
		text(w, 400, "an order has 1 to 100 items\n")
		return
	}
	lines := make([]Line, 0, len(o.Items))
	subtotal := 0
	for _, item := range o.Items {
		if item.Quantity < 1 || item.UnitPriceCents < 0 {
			text(w, 400, "a quantity is 1 or more, a price 0 or more\n")
			return
		}
		total := item.Quantity * item.UnitPriceCents
		subtotal += total
		lines = append(lines, Line{SKU: item.SKU, Quantity: item.Quantity, TotalCents: total})
	}
	tax := subtotal / 10
	writeJSON(w, 201, Receipt{
		CustomerID:    o.CustomerID,
		Lines:         lines,
		SubtotalCents: subtotal,
		TaxCents:      tax,
		TotalCents:    subtotal + tax,
	})
}

func signedIn(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Header.Get("Authorization") != "Bearer bench-token" {
			text(w, 401, "sign in\n")
			return
		}
		next.ServeHTTP(w, r)
	})
}

func main() {
	port := "8080"
	if len(os.Args) > 1 {
		port = os.Args[1]
	}
	all := users()
	api := http.NewServeMux()
	api.HandleFunc("GET /api/users", list(all))
	api.HandleFunc("GET /api/users/{id}", one(all))
	api.HandleFunc("POST /api/orders", order)
	mux := http.NewServeMux()
	mux.HandleFunc("GET /health", func(w http.ResponseWriter, r *http.Request) { text(w, 200, "ok\n") })
	mux.Handle("/api/", signedIn(api))
	fmt.Println("listening on " + port)
	if err := http.ListenAndServe("127.0.0.1:"+port, mux); err != nil {
		fmt.Println("cannot serve:", err)
	}
}
