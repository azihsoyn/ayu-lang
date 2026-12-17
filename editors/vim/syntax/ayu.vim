" Ayu syntax: the words and literals editors/vscode's grammar knows.
if exists('b:current_syntax')
  finish
endif

syntax keyword ayuConditional if else match
syntax keyword ayuRepeat while for in break continue
syntax keyword ayuStatement return
syntax keyword ayuConcurrency spawn school select
syntax keyword ayuContract requires ensures invariant decreases where
syntax keyword ayuKeyword fn const let var struct enum newtype trait impl capability derives with import as test bench
syntax keyword ayuStorage pub extern opaque linear
syntax keyword ayuBoolean true false
syntax keyword ayuSelf self
syntax keyword ayuBuiltinType Int Float Float32 Char Bool String Array Bytes Option Result Task Chan Listener Conn List Map Range Self

" A name that starts with an upper-case letter is a type, a trait or a
" constructor: Ayu requires it.
syntax match ayuType '\<\u\w*\>'
syntax match ayuFunction '\<\l\w*\>\ze('
syntax match ayuHole '?\l\w*'

syntax match ayuNumber '\<\d[0-9_]*\%(\.\d[0-9_]*\)\=\%([eE][+-]\=\d\+\)\=\>'
syntax match ayuNumber '\<0x[0-9a-fA-F_]\+\>'
syntax match ayuNumber '\<0b[01_]\+\>'

syntax match ayuEscape '\\\%([ntr0\\"'$]\|u{\x\+}\)' contained
syntax region ayuInterpolation matchgroup=ayuInterpolationDelimiter start='\${' end='}' contained contains=TOP
syntax region ayuString start='"' skip='\\\\\|\\"' end='"' contains=ayuEscape,ayuInterpolation
syntax match ayuChar "'\%(\\\%([ntr0\\'\"]\|u{\x\+}\)\|[^\\']\)'"

syntax keyword ayuTodo TODO FIXME XXX contained
syntax match ayuComment '//.*$' contains=ayuTodo,@Spell
syntax match ayuDocComment '///.*$' contains=ayuTodo,@Spell

highlight default link ayuConditional Conditional
highlight default link ayuRepeat Repeat
highlight default link ayuStatement Statement
highlight default link ayuConcurrency Keyword
highlight default link ayuContract PreProc
highlight default link ayuKeyword Keyword
highlight default link ayuStorage StorageClass
highlight default link ayuBoolean Boolean
highlight default link ayuSelf Identifier
highlight default link ayuBuiltinType Type
highlight default link ayuType Type
highlight default link ayuFunction Function
highlight default link ayuHole Special
highlight default link ayuNumber Number
highlight default link ayuEscape SpecialChar
highlight default link ayuInterpolationDelimiter Delimiter
highlight default link ayuString String
highlight default link ayuChar Character
highlight default link ayuTodo Todo
highlight default link ayuComment Comment
highlight default link ayuDocComment SpecialComment

let b:current_syntax = 'ayu'
