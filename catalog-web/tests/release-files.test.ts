import { describe, expect, it } from 'vitest'
import { buildTar, fileBasename } from '../src/lib/release-files'

function readAscii(bytes: Uint8Array, start: number, len: number): string {
  const slice = bytes.subarray(start, start + len)
  const nul = slice.indexOf(0)
  return new TextDecoder().decode(nul === -1 ? slice : slice.subarray(0, nul))
}

function verifyTarChecksum(header: Uint8Array): boolean {
  const stored = Number.parseInt(readAscii(header, 148, 8).trim(), 8)
  let sum = 0
  for (let i = 0; i < 512; i++) sum += i >= 148 && i < 156 ? 0x20 : header[i]
  return stored === sum
}

describe('verified Haps tar archive builder', () => {
  it('encodes files with valid USTAR checksums, modes, 0-byte files, and PAX long paths', async () => {
    const longPath =
      'iris-chat-1.0.0/Iris Chat.app/Contents/Frameworks/VeryLongFrameworkName.framework/Versions/A/Resources/deeply-nested-info-file.plist'
    const execData = new TextEncoder().encode('#!/bin/sh\necho hi\n')
    const emptyData = new Uint8Array(0)
    const longData = new TextEncoder().encode('<plist/>')

    const blob = buildTar(
      [
        { path: 'iris-chat-1.0.0/bin/iris', data: execData, executable: true },
        { path: 'iris-chat-1.0.0/empty.txt', data: emptyData, executable: false },
        { path: longPath, data: longData, executable: false },
      ],
      1_700_000_000,
    )
    const buf = new Uint8Array(await blob.arrayBuffer())
    expect(buf.byteLength % 512).toBe(0)

    // Entry 1: executable binary (header 0..512, data 512..1024)
    const h1 = buf.subarray(0, 512)
    expect(verifyTarChecksum(h1)).toBe(true)
    expect(readAscii(h1, 0, 100)).toBe('iris-chat-1.0.0/bin/iris')
    expect(Number.parseInt(readAscii(h1, 100, 8), 8)).toBe(0o755)
    expect(Number.parseInt(readAscii(h1, 124, 12), 8)).toBe(execData.byteLength)
    expect(buf.subarray(512, 512 + execData.byteLength)).toEqual(execData)

    // Entry 2: 0-byte non-executable file (header 1024..1536, no data blocks)
    const h2 = buf.subarray(1024, 1536)
    expect(verifyTarChecksum(h2)).toBe(true)
    expect(readAscii(h2, 0, 100)).toBe('iris-chat-1.0.0/empty.txt')
    expect(Number.parseInt(readAscii(h2, 100, 8), 8)).toBe(0o644)
    expect(Number.parseInt(readAscii(h2, 124, 12), 8)).toBe(0)

    // Entry 3: PAX extended header at 1536..2048, PAX payload at 2048..2560, file header at 2560..3072
    const paxH = buf.subarray(1536, 2048)
    expect(verifyTarChecksum(paxH)).toBe(true)
    expect(paxH[156]).toBe(0x78) // 'x'
    const paxSize = Number.parseInt(readAscii(paxH, 124, 12), 8)
    const paxText = new TextDecoder().decode(buf.subarray(2048, 2048 + paxSize))
    expect(paxText).toContain(` path=${longPath}\n`)

    const h3 = buf.subarray(2560, 3072)
    expect(verifyTarChecksum(h3)).toBe(true)
    expect(buf.subarray(3072, 3072 + longData.byteLength)).toEqual(longData)

    // Two 512-byte zero blocks at EOF
    expect(buf.subarray(buf.byteLength - 1024).every((b) => b === 0)).toBe(true)
  })

  it('extracts clean basenames for direct single-file downloads', () => {
    expect(fileBasename('bin/iris')).toBe('iris')
    expect(fileBasename('iris.exe')).toBe('iris.exe')
  })
})
