<!-- Made by `ayu docs` from src/std/ip; edit the `///` comments there. -->

# std/ip

std/ip: IP addresses and ranges of them, as values (SPEC §13.6). It is
pure.

```ayu
import "std/ip"

fn allowed(list: Array[String], peer: String) -> Result[Bool, ip.Error] {
  let set = ip.set(list)?    // ["203.0.113.0/24", "2001:db8::/32", "198.51.100.9"]
  Ok(set.contains(ip.parse(peer)?))
}
```

`ip.parse(text)` is an `ip.Addr`, IPv4 or IPv6. `ip.prefix("10.0.0.0/8")`
is a range, an `ip.Prefix`; one with bits set after its length
(`10.0.0.1/8`) is an error that says the range meant. `ip.set(items)` is
a list of ranges and addresses, and reads from JSON as one (`allowed:
ip.Set` in settings). Each has `contains`. Of an address:
`a.is_private()`, `is_loopback()`, `is_link_local()`, `is_unspecified()`.

**An address is read one way.** IPv4 is four numbers from 0 to 255 with
a `.` between them, and none with a 0 before it: `010.0.0.1` is an
error, since some readers take it as octal (8.0.0.1) and others as
decimal, which is how a check on one let a request through to another
(Go's `net.ParseIP` before 1.17). `1.2.3`, `127.1`, `0x7f.0.0.1` and a
number alone are errors too. IPv6 is as RFC 4291 writes it, in either
case, with one `::` at most, and an IPv4 address at its end if it is one;
a zone (`fe80::1%eth0`) is an error.

**An IPv4 address is one value however it is written**: `::ffff:1.2.3.4`
(as a listener for IPv4 and IPv6 gives an IPv4 peer) is `1.2.3.4`, so a
range of IPv4 addresses contains it. A reader that keeps them apart lets
an address that a list refuses through in its other form.

An `Addr` is written as RFC 5952 says (`2001:db8::1`, in lower case, the
longest run of zeros as `::`), ordered (IPv4 before IPv6, then by its
bits), a key of a `Map`, and a field of a struct that `derives Json`, as
its text. So are a `Prefix` and a `Set`'s items.

Who sent a request, `req.peer` and `req.client_ip(proxies: lb)`, is
std/http's, made of these values (SPEC §13.6).

`examples/ip.ayu` tests each of the above. On 4,000 addresses it reads
and writes what Go's `netip` does (after `Unmap`), and on 5,400 ranges
and addresses it says what `Prefix.Contains` says.

## Types

### Addr

```ayu fragment
pub opaque struct Addr derives Eq, Hash
```

An address: 128 bits, the first 64 in `hi`. An IPv4 address is held as
`::ffff:a.b.c.d`, and `v4` says it is one.

### Prefix

```ayu fragment
pub opaque struct Prefix derives Eq, Hash
```

A range of addresses: an address whose bits after the first `bits` are
0, and those bits.

### Set

```ayu fragment
pub opaque struct Set derives Eq
```

Ranges and addresses, as a list of those a program allows or refuses.

### Error

```ayu fragment
pub struct Error derives Eq {
  message: String
}
```

Why text is not an address or a range.

## Traits implemented

- `impl Show for Error`
- `impl Show for Addr`
- `impl Ord for Addr`
- `impl Show for Prefix`
- `impl json.ToJson for Addr`
- `impl json.FromJson for Addr`
- `impl json.ToJson for Prefix`
- `impl json.FromJson for Prefix`
- `impl json.FromJson for Set`
- `impl json.ToJson for Set`

## Functions

### parse

```ayu fragment
fn ip.parse(text: String) -> Result[ip.Addr, ip.Error]
```

The address `text` is, or why it is not one.

### prefix

```ayu fragment
fn ip.prefix(text: String) -> Result[ip.Prefix, ip.Error]
```

The range `text` is (`10.0.0.0/8`, `2001:db8::/32`), or why it is not
one. An address with bits set after the prefix's (`10.0.0.1/8`) is an
error: it is a range written as an address, or an address written with
the wrong length, and either is a list that does not say what was meant.

### set

```ayu fragment
fn ip.set(items: Array[String]) -> Result[ip.Set, ip.Error]
```

The ranges and addresses in `items` (`10.0.0.0/8`, `203.0.113.7`), or
the first that is neither, with its place in the list.

### Addr.is_v4

```ayu fragment
fn ip.Addr.is_v4(self: ip.Addr) -> Bool
```

Whether it is IPv4 (`::ffff:a.b.c.d` included).

### Addr.as_prefix

```ayu fragment
fn ip.Addr.as_prefix(self: ip.Addr) -> ip.Prefix
```

The range of it alone: `/32` or `/128`.

### Addr.is_loopback

```ayu fragment
fn ip.Addr.is_loopback(self: ip.Addr) -> Bool
```

`127.0.0.0/8`, `::1`.

### Addr.is_private

```ayu fragment
fn ip.Addr.is_private(self: ip.Addr) -> Bool
```

Addresses for a network of one's own: `10.0.0.0/8`, `172.16.0.0/12`,
`192.168.0.0/16` (RFC 1918) and `fc00::/7` (RFC 4193).

### Addr.is_link_local

```ayu fragment
fn ip.Addr.is_link_local(self: ip.Addr) -> Bool
```

`169.254.0.0/16`, `fe80::/10`.

### Addr.is_unspecified

```ayu fragment
fn ip.Addr.is_unspecified(self: ip.Addr) -> Bool
```

`0.0.0.0`, `::`.

### Prefix.addr

```ayu fragment
fn ip.Prefix.addr(self: ip.Prefix) -> ip.Addr
```

Its first address.

### Prefix.bits

```ayu fragment
fn ip.Prefix.bits(self: ip.Prefix) -> Int
```

How many of the first bits are the range's: 0 to 32 for IPv4, 0 to
128 for IPv6.

### Prefix.full_bits

```ayu fragment
fn ip.Prefix.full_bits(self: ip.Prefix) -> Int
```

Of the 128 bits that an IPv4 address is held in.

### Prefix.contains

```ayu fragment
fn ip.Prefix.contains(self: ip.Prefix, a: ip.Addr) -> Bool
```

Whether `a` is in it. An IPv4 range has no IPv6 address in it, and an
IPv6 range no IPv4 one (`::ffff:0:0/96` written as IPv6 is IPv4).

### Set.contains

```ayu fragment
fn ip.Set.contains(self: ip.Set, a: ip.Addr) -> Bool
```

Whether `a` is in one of its ranges.

### Set.prefixes

```ayu fragment
fn ip.Set.prefixes(self: ip.Set) -> Array[ip.Prefix]
```

Its ranges, in the order they were given (an address as `/32` or
`/128`).
