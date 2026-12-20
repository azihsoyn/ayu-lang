"""The one form of the tables in bench/README.md: a row for each benchmark, its
times in milliseconds, Ayu's first, and last how Ayu's compares with the
column after it."""

WHAT = {
    "fib": "function calls",
    "collatz": "a loop of arithmetic",
    "lists": "a linked list mapped, filtered, reversed",
    "arrays": "arrays built, mapped, filtered",
    "sieve": "an array changed in place",
    "trees": "allocating and freeing",
    "maps": "a map of numbers",
    "strings": "building and splitting text",
    "words": "words counted in a map",
    "results": "errors passed up with `?`",
    "sha256": "bit operations",
    "csvcheck": "100,000 CSV rows checked",
    "topk": "the nearest of 50,000 vectors",
    "routes": "an HTTP router, 203 routes",
    "json_read": "10,000 orders into structs",
    "json_write": "10,000 orders written",
    "json_twitter": "tweets",
    "json_citm": "a catalogue, indented",
    "json_canada": "numbers with fractions",
    "json_github": "API events",
    "json_gsoc": "long texts",
    "json_marine": "a 3D model, mostly numbers",
    "json_instruments": "small whole numbers",
    "json_random": "small objects",
    "json_fhir": "a patient's record, made up",
    "json_gosource": "a tree of Go's source",
    "json_unicode": "texts in many scripts",
    "pingpong": "an unbuffered channel",
    "spawn": "10,000 tasks started and joined",
    "pipeline": "a channel shared by 4 workers",
    "parallel": "`fib` in 8 tasks",
}


def header(columns):
    """The first two lines of a table with these columns."""
    times = [f"{column} (ms)" for column in columns]
    names = ["benchmark", "what it does", *times, f"ayu next to {columns[1]}"]
    rule = ["---", "---", *["---:"] * len(columns), "---"]
    return "| " + " | ".join(names) + " |\n| " + " | ".join(rule) + " |"


def row(name, times):
    """The line of one benchmark: a time in milliseconds for each column, or
    None where the language does not have the program."""
    cells = ["" if ms is None else f"{ms:.1f}" for ms in times]
    return "| " + " | ".join([f"`{name}`", WHAT.get(name, ""), *cells, beside(*times[:2])]) + " |"


def beside(ayu, other):
    """How Ayu's time compares: as `ayu-bench` says it."""
    if ayu is None or other is None:
        return ""
    ratio = ayu / other
    if 0.95 <= ratio <= 1.05:
        return "the same"
    return f"{ratio:.1f}x slower" if ratio > 1 else f"{1 / ratio:.1f}x faster"
