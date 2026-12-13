<!-- Made by `ayu docs` from src/std/xml; edit the `///` comments there. -->

# std/xml

std/xml: reading and writing XML (SPEC §13.6).

```ayu fragment
import "std/xml"

let feed = xml.parse(text)?                    // the document's element
let titles = feed.find_all("item").map(fn(e: xml.Element) -> String { e.text() })
let out = xml.write(xml.element("p").with_attr("id", "1").with_text("hi"))
let (r, events) = xml.reader().feed(chunk)?    // or a part at a time
```

XML 1.0 with namespaces, in UTF-8. What is read is a tree: an `Element`
has a name, attributes and children, each child an element, text, a
comment or a processing instruction. A name is its namespace's URI and
its local part, as the prefix it was written with declares them; the
prefix is kept too, so that writing a tree gives back the same names.

A document type is read past and not used: no DTD is read, from the text
or from elsewhere, and so no entity is expanded but the five XML defines
(`&amp;`, `&lt;`, `&gt;`, `&quot;`, `&apos;`) and character references
(`&#x41;`). A document type with declarations in it (`<!DOCTYPE a [ ...
]>`) is an error, as is an entity of another name: so reading XML cannot
read a file (XXE) or grow without end (entities in entities), whatever
the text holds.

Text that is not XML is reported with its line and column, and not with
what is written there: a document may hold a secret.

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
