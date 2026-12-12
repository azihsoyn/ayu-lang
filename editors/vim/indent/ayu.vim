" Ayu: a line is indented one level past the line before when that one ends
" with an open bracket, and one less when it starts with a closing one (the
" rules of editors/vscode's language configuration).
if exists('b:did_indent')
  finish
endif
let b:did_indent = 1

setlocal indentexpr=AyuIndent(v:lnum)
setlocal indentkeys=0{,0},0),0],!^F,o,O
let b:undo_indent = 'setlocal indentexpr< indentkeys<'

if exists('*AyuIndent')
  finish
endif

function! AyuIndent(lnum) abort
  let prev = prevnonblank(a:lnum - 1)
  if prev == 0
    return 0
  endif
  let ind = indent(prev)
  " The line before, without a comment at its end.
  let before = substitute(getline(prev), '\s*//.*$', '', '')
  if before =~# '[{[(]\s*$'
    let ind += shiftwidth()
  endif
  if getline(a:lnum) =~# '^\s*[}\])]'
    let ind -= shiftwidth()
  endif
  return ind < 0 ? 0 : ind
endfunction
