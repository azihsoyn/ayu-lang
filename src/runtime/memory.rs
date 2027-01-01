//! Reading and writing the guest's linear memory, shared (in a module with
//! threads) or not.

use super::Data;
use anyhow::{Result, anyhow};
use greent_wasmtime::wasmtime;
use wasmtime::{Caller, Linker};

/// Reads the string object at `ptr` from the module's exported memory:
/// `[0] len | [4..] bytes`.
pub(super) fn read_string(
    caller: &mut impl wasmtime::AsContextMut,
    memory: Option<wasmtime::Extern>,
    ptr: i64,
) -> Option<String> {
    let bytes = read_object(caller, memory, ptr, 4)?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// Reads the bytes of an object at `ptr` whose length is at `[0]` and whose
/// bytes start at `[start]`: 4 for a string, 8 for `Bytes`.
pub(super) fn read_object(
    caller: &mut impl wasmtime::AsContextMut,
    memory: Option<wasmtime::Extern>,
    ptr: i64,
    start: usize,
) -> Option<Vec<u8>> {
    let ptr = usize::try_from(ptr).ok()?;
    let bytes: Vec<u8> = match memory? {
        wasmtime::Extern::Memory(m) => {
            let data = m.data(&*caller);
            let len = u32::from_le_bytes(data.get(ptr..ptr + 4)?.try_into().ok()?) as usize;
            data.get(ptr + start..ptr + start + len)?.to_vec()
        }
        wasmtime::Extern::SharedMemory(m) => shared_object(&m, ptr, start)?,
        _ => return None,
    };
    Some(bytes)
}

/// `f` of the bytes of the object at `ptr`, as [`read_object`] finds them,
/// without copying them: for a pure function of a large `Bytes`
/// (`crc32_update`).
pub(super) fn with_object<R>(
    caller: &mut impl wasmtime::AsContextMut,
    memory: Option<wasmtime::Extern>,
    ptr: i64,
    start: usize,
    f: impl FnOnce(&[u8]) -> R,
) -> Option<R> {
    let ptr = usize::try_from(ptr).ok()?;
    match memory? {
        wasmtime::Extern::Memory(m) => {
            let data = m.data(&*caller);
            let len = u32::from_le_bytes(data.get(ptr..ptr + 4)?.try_into().ok()?) as usize;
            let end = (ptr + start).checked_add(len)?;
            Some(f(data.get(ptr + start..end)?))
        }
        wasmtime::Extern::SharedMemory(m) => {
            let data = m.data();
            let end = ptr.checked_add(start)?.checked_add(read_len(data, ptr)?)?;
            if end > data.len() {
                return None;
            }
            // SAFETY: the range is in the memory, and an object's bytes are
            // immutable once built: the thread passing it finished writing
            // it before the call, and no thread writes it during the call.
            let bytes = unsafe {
                std::slice::from_raw_parts(
                    data.as_ptr().add(ptr + start).cast::<u8>(),
                    end - ptr - start,
                )
            };
            Some(f(bytes))
        }
        _ => None,
    }
}

/// The length at `[0]` of the object at `ptr` in a shared memory.
fn read_len(data: &[std::cell::UnsafeCell<u8>], ptr: usize) -> Option<usize> {
    // SAFETY: as in `shared_object`.
    let cell = |i: usize| data.get(i).map(|c| unsafe { *c.get() });
    Some(u32::from_le_bytes([cell(ptr)?, cell(ptr + 1)?, cell(ptr + 2)?, cell(ptr + 3)?]) as usize)
}

/// [`read_object`] in a shared memory.
fn shared_object(m: &wasmtime::SharedMemory, ptr: usize, start: usize) -> Option<Vec<u8>> {
    let data = m.data();
    // SAFETY: a string is immutable once built, and the thread passing
    // it finished writing it before the call.
    let cell = |i: usize| data.get(i).map(|c| unsafe { *c.get() });
    let len =
        u32::from_le_bytes([cell(ptr)?, cell(ptr + 1)?, cell(ptr + 2)?, cell(ptr + 3)?]) as usize;
    (ptr + start..ptr + start + len)
        .map(cell)
        .collect::<Option<Vec<u8>>>()
}

/// [`read_string`] in a shared memory, without a store.
pub(super) fn read_shared_string(m: &wasmtime::SharedMemory, ptr: i64) -> Option<String> {
    let bytes = shared_object(m, usize::try_from(ptr).ok()?, 4)?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// Copies `bytes` into linear memory at `ptr`.
pub(super) fn write_bytes(
    caller: &mut impl wasmtime::AsContextMut,
    memory: Option<wasmtime::Extern>,
    ptr: usize,
    bytes: &[u8],
) -> wasmtime::Result<()> {
    match memory {
        Some(wasmtime::Extern::Memory(m)) => {
            m.write(caller, ptr, bytes).map_err(|e| err!("{e}"))?
        }
        Some(wasmtime::Extern::SharedMemory(m)) => {
            let data = m.data();
            let cells = data
                .get(ptr..ptr + bytes.len())
                .ok_or_else(|| err!("read buffer out of bounds"))?;
            for (cell, b) in cells.iter().zip(bytes) {
                // SAFETY: the buffer is a string this thread just allocated;
                // no other thread can see it until the call returns.
                unsafe { *cell.get() = *b };
            }
        }
        _ => return Err(err!("the module has no memory")),
    }
    Ok(())
}

/// The string argument at `ptr`.
/// Where the bytes of the `Bytes` at `ptr` are in the module's memory, and
/// how many they are; `None` if they are not inside it.
pub(super) fn bytes_place(
    caller: &mut impl wasmtime::AsContextMut,
    memory: Option<wasmtime::Extern>,
    ptr: i32,
) -> Option<(usize, usize)> {
    let ptr = ptr as u32 as usize;
    let (len, size) = match memory? {
        wasmtime::Extern::Memory(m) => {
            let data = m.data(&*caller);
            let len = u32::from_le_bytes(data.get(ptr..ptr + 4)?.try_into().ok()?);
            (len as usize, data.len())
        }
        wasmtime::Extern::SharedMemory(m) => {
            let data = m.data();
            let cells = data.get(ptr..ptr + 4)?;
            let mut word = [0u8; 4];
            for (b, c) in word.iter_mut().zip(cells) {
                // SAFETY: a read of one byte of a shared memory; a racing
                // write of the program's gives some value of it.
                *b = unsafe { *c.get() };
            }
            (u32::from_le_bytes(word) as usize, data.len())
        }
        _ => return None,
    };
    let at = ptr.checked_add(8)?;
    (at.checked_add(len)? <= size).then_some((at, len))
}

/// The address of the `len` bytes at `at` of the module's memory, which
/// must be inside it. It stays theirs while the memory does not move: a
/// shared one never does, and another only when the program grows it.
pub(super) fn memory_ptr(
    caller: &mut impl wasmtime::AsContextMut,
    memory: Option<wasmtime::Extern>,
    at: usize,
    len: usize,
) -> wasmtime::Result<*mut u8> {
    let (base, size) = match memory {
        Some(wasmtime::Extern::Memory(m)) => (m.data_ptr(&*caller), m.data_size(&*caller)),
        Some(wasmtime::Extern::SharedMemory(m)) => {
            let data = m.data();
            (data.as_ptr() as *mut u8, data.len())
        }
        _ => return Err(err!("the module has no memory")),
    };
    if at.checked_add(len).is_none_or(|end| end > size) {
        return Err(err!("a buffer out of bounds"));
    }
    // SAFETY: `at` is inside the memory, checked above.
    Ok(unsafe { base.add(at) })
}

pub(super) fn string_arg<T: Data>(caller: &mut Caller<'_, T>, ptr: i32) -> String {
    let memory = caller.get_export("memory");
    read_string(caller, memory, ptr as u32 as i64).unwrap_or_default()
}

/// Reads `len` bytes at `addr` of the module's memory, shared or not.
pub(super) fn read_memory<T: Data>(
    caller: &Caller<'_, T>,
    memory: Option<wasmtime::Extern>,
    addr: u32,
    len: u32,
) -> Option<Vec<u8>> {
    let (start, end) = (addr as usize, addr as usize + len as usize);
    match memory? {
        wasmtime::Extern::Memory(m) => m.data(caller).get(start..end).map(<[u8]>::to_vec),
        wasmtime::Extern::SharedMemory(m) => {
            let data = m.data();
            // SAFETY: the bytes of a value the thread itself holds; other
            // threads do not write an object they share.
            data.get(start..end)
                .map(|cells| cells.iter().map(|c| unsafe { *c.get() }).collect())
        }
        _ => None,
    }
}

/// Links `module`'s `take(buf, n)`: copies at most `n` bytes of the string
/// the thread's last call to that module left (see `Builtin::takes`) into
/// the buffer at `buf`.
pub(super) fn link_take<T: Data>(linker: &mut Linker<T>, module: &str) -> Result<()> {
    linker
        .func_wrap(
            module,
            "take",
            |mut caller: Caller<'_, T>, buf: i32, n: i32| -> wasmtime::Result<()> {
                let bytes = std::mem::take(&mut caller.data_mut().host().pending);
                let n = (n.max(0) as usize).min(bytes.len());
                let memory = caller.get_export("memory");
                write_bytes(&mut caller, memory, buf as u32 as usize, &bytes[..n])
            },
        )
        .map_err(|e| anyhow!("{e}"))?;
    Ok(())
}
