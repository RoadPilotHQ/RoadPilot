/**
 * Reads the saved test laps out of the application's WebView2 local storage (a LevelDB
 * folder). Read only: files are read into memory and nothing in the folder is written.
 * Only the lap keys are looked at.
 */
import { readFileSync, readdirSync } from 'node:fs'
import { join } from 'node:path'

const LAP_KEYS = ['roadpilot.testlaps.v2', 'roadpilot.testlap.v1']
const TABLE_FOOTER = 48
const LOG_BLOCK = 32768
const LOG_HEADER = 7

function varint(buffer, at) {
  let value = 0
  let factor = 1
  for (;;) {
    const byte = buffer[at++]
    value += (byte & 127) * factor
    if (byte < 128) return [value, at]
    factor *= 128
  }
}

export function snappy(input) {
  let [length, at] = varint(input, 0)
  const out = Buffer.alloc(length)
  let end = 0
  while (at < input.length) {
    const tag = input[at++]
    const kind = tag & 3
    if (kind === 0) {
      let size = tag >> 2
      if (size >= 60) {
        const bytes = size - 59
        size = input.readUIntLE(at, bytes)
        at += bytes
      }
      size += 1
      input.copy(out, end, at, at + size)
      at += size
      end += size
      continue
    }
    let size
    let offset
    if (kind === 1) {
      size = 4 + ((tag >> 2) & 7)
      offset = ((tag >> 5) << 8) | input[at++]
    } else {
      const bytes = kind === 2 ? 2 : 4
      size = 1 + (tag >> 2)
      offset = input.readUIntLE(at, bytes)
      at += bytes
    }
    for (let i = 0; i < size; i++, end++) out[end] = out[end - offset]
  }
  if (end !== length) throw new Error('damaged snappy block')
  return out
}

/** The entries of one table block, keys restored from their shared prefixes. */
function* blockEntries(block) {
  const restarts = block.readUInt32LE(block.length - 4)
  const end = block.length - 4 - 4 * restarts
  let at = 0
  let key = Buffer.alloc(0)
  while (at < end) {
    let shared, unshared, size
    ;[shared, at] = varint(block, at)
    ;[unshared, at] = varint(block, at)
    ;[size, at] = varint(block, at)
    key = Buffer.concat([key.subarray(0, shared), block.subarray(at, at + unshared)])
    at += unshared
    yield [key, block.subarray(at, at + size)]
    at += size
  }
}

function readBlock(file, offset, size) {
  const data = file.subarray(offset, offset + size)
  return file[offset + size] === 1 ? snappy(data) : data
}

/** Every write of a sorted table: `{ sequence, key, value }`, `value` null for a deletion. */
function* tableWrites(file) {
  const footer = file.subarray(file.length - TABLE_FOOTER)
  // The footer starts with two block handles (offset and size): meta index, then index.
  const numbers = []
  for (let i = 0, at = 0; i < 4; i++) [numbers[i], at] = varint(footer, at)
  const [, , indexOffset, indexSize] = numbers
  for (const [, handle] of blockEntries(readBlock(file, indexOffset, indexSize))) {
    const [offset, next] = varint(handle, 0)
    const [size] = varint(handle, next)
    for (const [internal, value] of blockEntries(readBlock(file, offset, size))) {
      const tail = internal.readBigUInt64LE(internal.length - 8)
      yield {
        sequence: Number(tail >> 8n),
        key: internal.subarray(0, internal.length - 8),
        value: (tail & 255n) === 1n ? value : null,
      }
    }
  }
}

/** Every write of a write-ahead log. A record cut off at the end is ignored. */
export function* logWrites(file) {
  let at = 0
  let record = []
  while (at + LOG_HEADER <= file.length) {
    const left = LOG_BLOCK - (at % LOG_BLOCK)
    if (left < LOG_HEADER) {
      at += left
      continue
    }
    const size = file.readUInt16LE(at + 4)
    const type = file[at + 6]
    const part = file.subarray(at + LOG_HEADER, at + LOG_HEADER + size)
    at += LOG_HEADER + size
    if (part.length < size) return
    if (type === 1 || type === 2) record = [part]
    else record.push(part)
    if (type !== 1 && type !== 4) continue
    const batch = Buffer.concat(record)
    const sequence = Number(batch.readBigUInt64LE(0))
    const count = batch.readUInt32LE(8)
    let next = 12
    for (let i = 0; i < count; i++) {
      const tag = batch[next++]
      let length
      ;[length, next] = varint(batch, next)
      const key = batch.subarray(next, next + length)
      next += length
      let value = null
      if (tag === 1) {
        ;[length, next] = varint(batch, next)
        value = batch.subarray(next, next + length)
        next += length
      }
      yield { sequence: sequence + i, key, value }
    }
  }
}

/** Chromium stores a string with a leading byte: 0 for UTF-16, 1 for Latin-1. */
const decode = (value) => value.subarray(1).toString(value[0] === 0 ? 'utf16le' : 'latin1')

/** The newest value of each lap key in the given writes. */
export function lapValues(writes) {
  const newest = new Map()
  for (const { sequence, key, value } of writes) {
    // `_<origin>\0<encoding byte><key>`
    const name = key.subarray(key.indexOf(0) + 2).toString('latin1')
    if (!LAP_KEYS.includes(name)) continue
    if ((newest.get(name)?.sequence ?? -1) < sequence) newest.set(name, { sequence, value })
  }
  return new Map([...newest].flatMap(([name, { value }]) => (value ? [[name, decode(value)]] : [])))
}

/** The saved laps in a LevelDB folder, as the application stored them. */
export function readLaps(folder) {
  const writes = []
  for (const name of readdirSync(folder)) {
    if (!/\.(ldb|log)$/.test(name)) continue
    const file = readFileSync(join(folder, name))
    for (const write of name.endsWith('.ldb') ? tableWrites(file) : logWrites(file)) {
      writes.push(write)
    }
  }
  const values = lapValues(writes)
  const list = values.get('roadpilot.testlaps.v2')
  if (list !== undefined) return JSON.parse(list)
  const old = values.get('roadpilot.testlap.v1')
  return old === undefined ? [] : [{ ...JSON.parse(old), id: 'first' }]
}
