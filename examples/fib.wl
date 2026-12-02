// Recursive and iterative Fibonacci.

pub fn fib(n: int) -> int {
    if n < 2 {
        return n;
    }
    return fib(n - 1) + fib(n - 2);
}

pub fn fib_iter(n: int) -> int {
    let a = 0;
    let b = 1;
    let i = 0;
    while i < n {
        let next = a + b;
        a = b;
        b = next;
        i = i + 1;
    }
    return a;
}

pub fn main() {
    let i = 0;
    while i <= 10 {
        print(fib(i));
        i = i + 1;
    }
}
