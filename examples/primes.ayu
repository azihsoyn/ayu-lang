// Prints every prime below `limit`.

fn is_prime(n: int) -> bool {
    if n < 2 {
        return false;
    }
    let d = 2;
    while d * d <= n {
        if n % d == 0 {
            return false;
        }
        d = d + 1;
    }
    return true;
}

pub fn main() {
    let limit = 50;
    let n = 0;
    while n < limit {
        if is_prime(n) {
            print(n);
        }
        n = n + 1;
    }
}
