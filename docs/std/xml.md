<!-- Made by `ayu docs` from src/std/xml; edit the `///` comments there. -->

# std/xml

std/xml: reading and writing XML 1.0 with namespaces (SPEC §13.6). It is
pure.

```ayu
import "std/xml"

fn titles(text: String) -> Result[Array[String], xml.Error] {
  let feed = xml.parse(text)?
  Ok(feed.find_all("item").map(fn(e: xml.Element) -> String { e.text() }))
}

fn paragraph() -> String = xml.write(xml.element("p").with_attr("id", "1").with_text("a < b"))
```

**What is read is a tree**, as Python's `ElementTree` and .NET's `XDocument` read
it. `xml.parse(text)` gives the document's `Element`: its `name`, the `prefix` it
was written with, its `attrs` in the order written, and its `children`. Each child
is a `Node`: `Element`, `Text`, `Comment` or `Instruction(target, data)`. A CDATA
section is text, joined to the text beside it. The declaration, a document type,
and comments and instructions outside the element are checked and not kept.

**A name is its namespace and its local part** (`xml.Name { space, local }`), as
the prefixes in scope declare them. An attribute written without a prefix is in no
namespace, whatever the default namespace is, as Namespaces in XML 1.0 says.

- `e.attr("id")` is the value of an attribute without a prefix, and
`e.attr_in(space, local)` names its namespace.
- `e.find("item")` and `e.find_all("item")` are the elements it holds of that local
name, in any namespace, and `find_in` and `find_all_in` name the namespace too.
- `e.elements()` is the elements it holds, and `e.text()` all the text in it, its
elements' too (`<p>a <b>b</b></p>` is `"a b"`).

**No DTD is read**, from the text or from anywhere else, and no entity is expanded
but XML's five (`&amp;`, `&lt;`, `&gt;`, `&quot;`, `&apos;`) and character
references (`&#x41;`). A document type is read past (`<!DOCTYPE html>`, or one that
names a DTD it does not read). One with declarations in it (`<!DOCTYPE a [ ... ]>`)
is an error, as is any other entity. So reading XML cannot read a file or ask a
server for one (XXE), and cannot grow without end through entities in entities
("billion laughs"), whatever the text holds.

What XML 1.0 refuses is refused: a tag that does not close, an attribute written
twice (or twice under two prefixes of one namespace), `<` in a value, `]]>` in
text, `--` in a comment, a prefix not declared, a character XML does not allow,
written or as a reference. Line ends are read as `\n`, and in a value tabs and line
ends are read as spaces (as XML 1.0 normalizes attribute values). Only XML 1.0 in UTF-8 is read: an
`encoding` in the declaration other than UTF-8 is an error.

**What a document can cost is bounded.** Elements nest at most 256 deep, as
libxml2's default limit: deeper is an error, not a stack that runs out. A document
is read in time in proportion to its length, however many attributes an element has
(`tests/data/scales/std.ayu`).

Text that is not XML is reported with its line and column, and never with what is
written there: a document may hold a secret.

**`xml.write(e)` writes an element as XML** that `parse` reads back as it, and
`xml.document(e)` adds the declaration before it and a line end after it.

- `&`, `<` and `>` are written as references; in a value `"`, tabs and line ends
too, so that they read back as they were. A character XML does not allow is
written as U+FFFD.
- A prefix that is not declared where it is used is declared on the element, and
an attribute in a namespace that has no prefix is given one (`ns1`). So a tree
built with `xml.element_in(space, prefix, local)` writes as it should, and a tree
read and written is the same text, its prefixes the same.
- `--` cannot be in a comment, nor `?>` in an instruction: a space is written
between their characters.

An `Element` shows as the XML `write` gives.

**XML read a part at a time**, as Go's `xml.Decoder` and Java's StAX read it, for a
document larger than is held at once. `xml.reader()` gives a `Reader`, and
`r.feed(chunk)` the reader after the part and the `Event`s that ended in it:
`Start(element)` (its name, prefix and attributes, no children), `End(name)`, and
`Content(node)` for text, a comment or an instruction. `r.finish()` gives the rest.
`xml.events(text)` gives the events of a whole text, and `parse` is built on them, so
the two read the same and refuse the same, at the same line and column.

- A part may end anywhere: in a tag, a reference, a line end (`\r` then `\n`) or a
character. Bytes that are not UTF-8 are an error at their line and column.
- A tag, comment, instruction or document type is held until it ends, up to 1 MiB
(`r.max_markup_bytes(n)`): a longer one is an error. Text and CDATA are given at
the next markup and are not held to the limit.
- `examples/xml.ayu` feeds each of its texts, XML or not, 1, 2, 3, 7, 64 and 4096
bytes at a time, and checks that the events, or the error, are those of the text
read whole.

**Elements found by a path**, in the part of XPath that Python's `ElementTree`
reads. `xml.path(text)` reads a path, or gives an `Error` at its column, and
`e.query(p)` gives the elements it leads to from `e`, in the order they are
written, each once; `e.query_first(p)` the first.

- Steps: `item` (in any namespace, as `find`), `{uri}item`, `{}item` (in none),
`{uri}*`, `*`, `.`, `..`, `a/b`, and `a//b` for `b` anywhere under `a`
(`.//b` under `e`). A path starts at `e`: one that begins with `/` is an error.
- Predicates: `[@id]`, `[@id='3']`, `[@id!='3']` (an element that has `id`),
`[c]`, `[c='x']`, `[.='x']`, and positions `[2]`, `[last()]`, `[last()-1]`,
counted in each element. A text compared with is all of an element's text, as
`text` gives it. A prefix (`x:item`) is an error: no prefixes are declared in a
path, so a namespace is written as its URI.
- Each element is walked once however many ways lead to it (`.//a//b`), so a
path through n elements takes time in n log n (`tests/data/scales/std.ayu`).

```ayu run
import "std/xml"

pub fn main() with Stdio {
  let shop = "<shop><item id=\"1\">Pen</item><item id=\"3\">Ink</item></shop>"
  match (xml.parse(shop), xml.path(".//item[@id='3']")) {
    (Ok(e), Ok(p)) => print(e.query(p).map(fn(i: xml.Element) -> String { i.text() }).join(", "))
    _ => print("not read")
  }
}
```
```output
Ink
```

**A struct or enum written and read as XML by `derives Xml`** (or `ToXml`, `FromXml`), as Go's
`encoding/xml`, .NET's `XmlSerializer` and Java's JAXB do. `xml.encode(x)` writes a
value, `xml.decode(text)` reads one, and `xml.to_element` and `xml.from_element` do
the same with a tree.

- A field is an element the struct's element holds, of the field's name; `Option[...]`
may be missing, and `Array[...]` is each element of that name, in order.
`@xml(attr)` makes a field an attribute, and `@xml(text)` the text the element
holds. `@xml(name: "...")` gives another name, and `@xml(space: "uri")` a
namespace.
- The struct's element is of the struct's name, or its `@xml(name: ...)`, in its
`@xml(space: ...)`. Its fields' elements are in that namespace too when written,
and read by their local name in any namespace, as `find` reads them.
- `String`, `Int`, `Float` and `Bool` are text (`true`, `false`, `1` or `0` read
as a `Bool`); a number or a `Bool` is read without the spaces around it. Another
type implements `ToXml` and `FromXml`, or derives them.
- An element or attribute the type does not have is read past, unless the type says
`@xml(strict)`, as `@json(strict)`.
- An error in what the text holds names where by the elements' names
(`<part>: attribute code: expected an Int`), and never quotes the value.
- A field that is an attribute or the text is one value, not an `Array`, and a struct
has one field of text at most:

```ayu error an attribute is one value: 'tags' is an Array
import "std/xml"

struct Item derives Xml {
  @xml(attr) tags: Array[String]
}
```

- **An enum none of whose constructors holds a value** is text, the constructor's name
(`<size>Small</size>`, or an attribute `size="Small"`), as JSON's `"Small"`. It is
read without the spaces around it, and another name is an error that lists them:
`expected Small or Large`.
- **Any other enum** holds one element, named for the constructor, as XML Schema's
`choice` and JAXB do: `<shape><Dot/></shape>`, `<shape><Circle>1.5</Circle></shape>`
for one value, and `<shape><Label><text>a</text><size>3</size></Label></shape>` for
named values, each an element as a struct's field is. An element that is no
constructor's is read past, unless the enum says `@xml(strict)`, which also refuses
a second constructor's element and, in one with named values, an element it does
not have. None is an error that lists them: `expected an element <Dot>, <Circle> or
<Label>`.
- `@xml(name: "...")` before a constructor gives it another name, and `@xml(space:
"uri")` a namespace. A newtype that derives `Xml` is the value it wraps.
- A constructor that holds several values without names is an error, as its XML would
not say which is which:

```ayu error holds 2 values without names
import "std/xml"

enum Shape derives Xml { Dot, Rect(Float, Float) }
```

```ayu run
import "std/xml"

@xml(name: "item")
struct Item derives Xml {
  @xml(attr) id: Int
  name: String
  tags: Array[String]
}

pub fn main() with Stdio {
  print(xml.encode(Item { id: 3, name: "Pen", tags: ["blue", "fine"] }))
  let back: Result[Item, xml.Error] = xml.decode("<item id=\"4\"><name>Ink</name></item>")
  match back {
    Ok(i) => print("${i.id} ${i.name} ${i.tags.len()}")
    Err(why) => print("not read: ${why}")
  }
}
```
```output
<item id="3"><name>Pen</name><tags>blue</tags><tags>fine</tags></item>
4 Ink 0
```

Not read, on purpose: DTDs and entities (above), XML 1.1, encodings other
than UTF-8, XSLT and XML Schema, and XML signatures (XML-DSig).

`examples/xml.ayu` tests each of the above.

## Types

### Error

```ayu fragment
pub struct Error derives Eq {
  line: Int
  column: Int
  message: String
}
```

Why text is not XML, or not the value asked for: where (line 0 where
there is no place, as for a value read from a tree), and what is wrong.

### Name

```ayu fragment
pub struct Name derives Eq, Show {
  space: String
  local: String
}
```

A name: the URI of its namespace ("" for none) and its local part. An
`xmlns` declaration's name is in the namespace `xmlns` is
(`http://www.w3.org/2000/xmlns/`), as in the DOM.

### Attr

```ayu fragment
pub struct Attr derives Eq, Show {
  name: Name
  prefix: String
  value: String
}
```

An attribute: its name, the prefix it was written with ("" for none),
and its value, with references replaced.

### Node

```ayu fragment
pub enum Node derives Eq, Show {
  Element(Element)
  // Text, with references replaced; a CDATA section is text too, joined to
  // the text beside it.
  Text(String)
  Comment(String)
  // `<?target data?>`
  Instruction(String, String)
}
```

What an element holds.

### Element

```ayu fragment
pub struct Element derives Eq {
  name: Name
  prefix: String
  attrs: Array[Attr]
  children: Array[Node]
}
```

An element: its name, the prefix it was written with ("" for none), its
attributes in the order written (namespace declarations among them), and
what it holds.

### Path

```ayu fragment
pub opaque struct Path derives Eq, Show
```

A path to elements, in the part of XPath that Python's ElementTree reads:

```text
item          the elements it holds named `item`, in any namespace
{uri}item     ... in the namespace `uri`; `{}item` in none, `{uri}*` any name in it
*             every element it holds
.             the element itself
..            the element around it (none above where `query` began)
a/b           each `b` in each `a`
.//b          each `b` anywhere under it; `a//b` anywhere under each `a`
b[@id]        ... with the attribute `id` (in no namespace; `@{uri}id` in one)
b[@id='3']    ... whose `id` is "3"; `!=` for one that is not, `"3"` as well as `'3'`
b[c]          ... holding a `c`
b[c='x']      ... holding a `c` whose text is "x" (`!=` for not)
b[.='x']      ... whose text is "x" (`!=` for not)
b[2]          ... the second `b` in each element (counted from 1); `[last()]`, `[last()-1]`
```

A path starts at the element `query` is called on, so one that begins
with `/` is an error: `.//b` is `b` anywhere. A text compared with is all
the text in an element, as `text` gives it, and predicates are applied
one after another: `b[@id][1]` is the first `b` with an `id`.

### Event

```ayu fragment
pub enum Event derives Eq, Show {
  // An element's start: its name, prefix and attributes. Its `children` are
  // empty: they are the events up to its `End`.
  Start(Element)
  // An element's end; `<a/>` is a start and an end.
  End(Name)
  // Text in an element (references replaced, CDATA joined to it), or a
  // comment or an instruction, in the element or around it. Never an
  // `Element`: an element is its start and its end.
  Content(Node)
}
```

What a `Reader` gives, in the order it is in the text.

### Reader

```ayu fragment
pub opaque struct Reader
```

Reads XML a part at a time, as it arrives: from a file, or from a request
that is larger than is held at once. `feed` gives the events each part
ends, and `finish` those after the last.

```ayu fragment
var r = xml.reader()
let (r2, events) = r.feed(chunk)?
```

It reads what `parse` reads, and refuses what it refuses, at the same line
and column. A tag, comment, instruction or document type is held whole
until it ends, up to 1 MiB (`max_markup_bytes`): a longer one is an error.
Text and CDATA are held only until the next markup, however long.

### ToXml

```ayu fragment
pub trait ToXml {
  fn to_xml(self, e: Element) -> Element

  /// The name of an element that is a value of this type: a struct's own
  /// name, or its `@xml(name: ...)`. (`of` only names the type.)
  fn xml_name(of: Option[Self]) -> Name = Name { space: "", local: "value" }
}
```

A value written as XML: what it adds to the element it is, its
attributes and what it holds. `derives Xml` (or `ToXml`) writes it for a
struct, as each field says (SPEC §13.6):

```ayu fragment
@xml(name: "item")
struct Item derives Xml {
  @xml(attr) id: Int        // an attribute
  name: String              // an element it holds, <name>
  tags: Array[String]       // one <tags> each
  note: Option[String]      // <note>, or none
}

let text = xml.encode(item)
```

### FromXml

```ayu fragment
pub trait FromXml {
  fn from_xml(e: Element) -> Result[Self, Error]
}
```

A value read from XML: from the element it is. `derives Xml` (or
`FromXml`) reads it for a struct. An element or attribute the type does
not have is read past, unless the type says `@xml(strict)`.

## Traits implemented

- `impl Show for Error`
- `impl Show for Element`
- `impl ToXml for String`
- `impl FromXml for String`
- `impl ToXml for Int`
- `impl FromXml for Int`
- `impl ToXml for Float`
- `impl FromXml for Float`
- `impl ToXml for Bool`
- `impl FromXml for Bool`

## Functions

### element

```ayu fragment
fn xml.element(local: String) -> xml.Element
```

An element of this local name, in no namespace, empty.

### element_in

```ayu fragment
fn xml.element_in(space: String, prefix: String, local: String) -> xml.Element
```

An element in the namespace `space`, written with `prefix` ("" for the
default namespace). `write` declares the prefix where it is not already.

### Element.attr

```ayu fragment
fn xml.Element.attr(self: xml.Element, local: String) -> Option[String]
```

The value of the attribute of this local name in no namespace: the
attributes written without a prefix.

### Element.attr_in

```ayu fragment
fn xml.Element.attr_in(self: xml.Element, space: String, local: String) -> Option[String]
```

The value of the attribute of this namespace and local name.

### Element.with_attr

```ayu fragment
fn xml.Element.with_attr(self: xml.Element, local: String, value: String) -> xml.Element
```

The element with the attribute `local` (in no namespace) set to
`value`: in its place if it was there, else after the others.

### Element.with_child

```ayu fragment
fn xml.Element.with_child(self: xml.Element, child: xml.Element) -> xml.Element
```

The element with `child` after what it holds.

### Element.with_text

```ayu fragment
fn xml.Element.with_text(self: xml.Element, text: String) -> xml.Element
```

The element with `text` after what it holds.

### Element.elements

```ayu fragment
fn xml.Element.elements(self: xml.Element) -> Array[xml.Element]
```

The elements it holds, in order.

### Element.find

```ayu fragment
fn xml.Element.find(self: xml.Element, local: String) -> Option[xml.Element]
```

The first element it holds of this local name, in any namespace.
`find_in` names the namespace too.

### Element.find_all

```ayu fragment
fn xml.Element.find_all(self: xml.Element, local: String) -> Array[xml.Element]
```

The elements it holds of this local name, in any namespace.

### Element.find_in

```ayu fragment
fn xml.Element.find_in(self: xml.Element, space: String, local: String) -> Option[xml.Element]
```

The first element it holds of this namespace and local name.

### Element.find_all_in

```ayu fragment
fn xml.Element.find_all_in(self: xml.Element, space: String, local: String) -> Array[xml.Element]
```

The elements it holds of this namespace and local name.

### Element.text

```ayu fragment
fn xml.Element.text(self: xml.Element) -> String
```

All the text in it, its elements' too, in order: `<p>a <b>b</b></p>`
is "a b". Comments and instructions are not text.

### Element.query

```ayu fragment
fn xml.Element.query(self: xml.Element, path: xml.Path) -> Array[xml.Element]
```

The elements `path` leads to from this one (`xml.path`), in the order
they are written, each once.

### Element.query_first

```ayu fragment
fn xml.Element.query_first(self: xml.Element, path: xml.Path) -> Option[xml.Element]
```

The first element `path` leads to from this one, if any.

### path

```ayu fragment
fn xml.path(text: String) -> Result[xml.Path, xml.Error]
```

Reads a path (above). An error says where in the path it is wrong: line
1, and the column.

```ayu fragment
let p = xml.path(".//item[@id='3']")?
let found = feed.query(p)
```

### parse

```ayu fragment
fn xml.parse(source: String) -> Result[xml.Element, xml.Error]
```

Reads XML text: its element, with what is in it. What is before and after
the element (the declaration, a document type, comments, instructions) is
checked and not kept.

### events

```ayu fragment
fn xml.events(source: String) -> Result[Array[xml.Event], xml.Error]
```

What XML text holds, in order, as a `Reader` gives it: each element's
start and end, and the text, comments and instructions between.

### reader

```ayu fragment
fn xml.reader() -> xml.Reader
```

A reader, with markup of 1 MiB at most.

### Reader.max_markup_bytes

```ayu fragment
fn xml.Reader.max_markup_bytes(self: xml.Reader, n: Int) -> xml.Reader requires n > 0
```

Requires `n > 0`.

With another limit on a tag, comment, instruction or document type, in
bytes.

### Reader.feed

```ayu fragment
fn xml.Reader.feed(self: xml.Reader, chunk: Bytes) -> Result[(xml.Reader, Array[xml.Event]), xml.Error]
```

The reader after `chunk`, and the events that ended in it. A part may
end anywhere: in a tag, in a reference, in a character.

### Reader.finish

```ayu fragment
fn xml.Reader.finish(self: xml.Reader) -> Result[Array[xml.Event], xml.Error]
```

The events after the last part. Text that ends before the document's
element does is an error.

### write

```ayu fragment
fn xml.write(e: xml.Element) -> String
```

The element as XML text, which `parse` reads back as it. A prefix that is
not declared where it is used is declared on the element; an attribute
in a namespace written without a prefix is given one (`ns1`, ...).

### document

```ayu fragment
fn xml.document(e: xml.Element) -> String
```

The element as an XML document: a declaration, it, and a line end.

### to_element

```ayu fragment
fn xml.to_element[T: xml.ToXml](x: T) -> xml.Element
```

A value as an element: of its type's name (`xml_name`).

### from_element

```ayu fragment
fn xml.from_element[T: xml.FromXml](e: xml.Element) -> Result[T, xml.Error]
```

A value from an element, whatever the element's name.

### encode

```ayu fragment
fn xml.encode[T: xml.ToXml](x: T) -> String
```

A value as XML text: `write(to_element(x))`.

### decode

```ayu fragment
fn xml.decode[T: xml.FromXml](text: String) -> Result[T, xml.Error]
```

A value read from XML text: `parse`, then `from_element`. An error in
the text has its line and column; one in what the text holds (an element
missing, a number that is not one) says where by the elements' names.

### child_value

```ayu fragment
fn xml.child_value[T: xml.FromXml](e: xml.Element, space: String, local: String) -> Result[T, xml.Error]
```

The element `e` holds of this name, read as a `T`: an error if there is none.

### maybe_child_value

```ayu fragment
fn xml.maybe_child_value[T: xml.FromXml](e: xml.Element, space: String, local: String) -> Result[Option[T], xml.Error]
```

The element `e` holds of this name, read as a `T`, or `None` if there is none.

### child_values

```ayu fragment
fn xml.child_values[T: xml.FromXml](e: xml.Element, space: String, local: String) -> Result[Array[T], xml.Error]
```

Each element `e` holds of this name, read as a `T`, in order.

### attr_value

```ayu fragment
fn xml.attr_value[T: xml.FromXml](e: xml.Element, space: String, local: String) -> Result[T, xml.Error]
```

The attribute of this name read as a `T` (as the text of an element):
an error if there is none.

### maybe_attr_value

```ayu fragment
fn xml.maybe_attr_value[T: xml.FromXml](e: xml.Element, space: String, local: String) -> Result[Option[T], xml.Error]
```

The attribute of this name read as a `T`, or `None` if there is none.

### text_value

```ayu fragment
fn xml.text_value[T: xml.FromXml](e: xml.Element) -> Result[T, xml.Error]
```

The text `e` holds itself, read as a `T`.

### with_child_value

```ayu fragment
fn xml.with_child_value[T: xml.ToXml](e: xml.Element, space: String, local: String, x: T) -> xml.Element
```

`e` with an element of this name, `x` written in it, after what it holds.
An element in no namespace is in the namespace of `e`.

### with_maybe_child_value

```ayu fragment
fn xml.with_maybe_child_value[T: xml.ToXml](e: xml.Element, space: String, local: String, x: Option[T]) -> xml.Element
```

`e` with an element of this name for `x` if it is `Some`.

### with_child_values

```ayu fragment
fn xml.with_child_values[T: xml.ToXml](e: xml.Element, space: String, local: String, xs: Array[T]) -> xml.Element
```

`e` with an element of this name for each of `xs`, in order.

### new_child

```ayu fragment
fn xml.new_child(e: xml.Element, space: String, local: String) -> xml.Element
```

An empty element of this name, to go in `e`: in no namespace, it is in
the namespace of `e`, with its prefix.

### with_attr_value

```ayu fragment
fn xml.with_attr_value[T: xml.ToXml](e: xml.Element, space: String, local: String, x: T) -> xml.Element
```

`e` with the attribute of this name, `x` written as its value.

### with_text_value

```ayu fragment
fn xml.with_text_value[T: xml.ToXml](e: xml.Element, x: T) -> xml.Element
```

`e` with `x` written as text it holds.

### only_known

```ayu fragment
fn xml.only_known(e: xml.Element, attrs: Array[xml.Name], children: Array[xml.Name]) -> Result[(), xml.Error]
```

For `@xml(strict)`: an error if `e` has an attribute (but a namespace
declaration) or holds an element that is not one of these names.

### text_choice

```ayu fragment
fn xml.text_choice(e: xml.Element, names: Array[String]) -> Result[Int, xml.Error]
```

For an enum none of whose constructors holds a value: which of `names`
the text `e` holds is, without the spaces around it.

### choice

```ayu fragment
fn xml.choice(e: xml.Element, names: Array[xml.Name], strict: Bool) -> Result[(Int, xml.Element), xml.Error]
```

For any other enum: the element `e` holds that is one of `names`, a
constructor's, and which. With `strict`, another element, or a second
constructor's, is an error; without, they are read past.

### within

```ayu fragment
fn xml.within[T](c: xml.Element, read: fn() -> Result[T, xml.Error]) -> Result[T, xml.Error]
```

What a constructor's element `c` holds, read by `read`: an error says
`c`'s name before it.
