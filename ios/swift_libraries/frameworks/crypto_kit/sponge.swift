// Keeps the running state of a SHA-3 hash.
//
// Used by SHA3-256, SHA3-384, and SHA3-512.
// Uses the Keccak permutation and the SHA-3 padding in FIPS 202.
//
// Main parts, in order: the round constants, input, final padding, and permutation.

import Foundation

struct HashSponge: Sendable {
    private static let rotation = [
        0, 1, 62, 28, 27,
        36, 44, 6, 55, 20,
        3, 10, 43, 25, 39,
        41, 45, 15, 21, 8,
        18, 2, 61, 56, 14,
    ]
    private static let roundConstants: [UInt64] = [
        0x0000000000000001, 0x0000000000008082, 0x800000000000808a, 0x8000000080008000,
        0x000000000000808b, 0x0000000080000001, 0x8000000080008081, 0x8000000000008009,
        0x000000000000008a, 0x0000000000000088, 0x0000000080008009, 0x000000008000000a,
        0x000000008000808b, 0x800000000000008b, 0x8000000000008089, 0x8000000000008003,
        0x8000000000008002, 0x8000000000000080, 0x000000000000800a, 0x800000008000000a,
        0x8000000080008081, 0x8000000000008080, 0x0000000080000001, 0x8000000080008008,
    ]

    private var lanes = Array(repeating: UInt64(0), count: 25)
    private var position = 0
    private let rate: Int

    init(rate: Int) {
        self.rate = rate
    }

    mutating func update(_ input: UnsafeRawBufferPointer) {
        for byte in input {
            mix(byte, at: position)
            position += 1
            if position == rate {
                permute()
                position = 0
            }
        }
    }

    /// The hash of everything so far.
    ///
    /// The first padding byte tells SHA-3 (0x06) from SHAKE (0x1f).
    func finalize(count: Int, padding: UInt8 = 0x06) -> Data {
        var finished = self
        finished.mix(padding, at: position)
        finished.mix(0x80, at: rate - 1)
        finished.permute()
        var result = Data()
        var offset = 0
        while result.count < count {
            if offset == rate {
                finished.permute()
                offset = 0
            }
            result.append(UInt8(truncatingIfNeeded: finished.lanes[offset / 8] >> (8 * (offset % 8))))
            offset += 1
        }
        return result
    }

    private mutating func mix(_ byte: UInt8, at offset: Int) {
        lanes[offset / 8] ^= UInt64(byte) << (8 * (offset % 8))
    }

    private static func rotate(_ word: UInt64, by shift: Int) -> UInt64 {
        (word << shift) | (word >> (64 - shift))
    }

    private mutating func permute() {
        var parity = Array(repeating: UInt64(0), count: 5)
        var moved = Array(repeating: UInt64(0), count: 25)
        for round in Self.roundConstants {
            for column in 0..<5 {
                parity[column] = lanes[column] ^ lanes[column + 5] ^ lanes[column + 10]
                    ^ lanes[column + 15] ^ lanes[column + 20]
            }
            for column in 0..<5 {
                let change = parity[(column + 4) % 5] ^ Self.rotate(parity[(column + 1) % 5], by: 1)
                for row in 0..<5 {
                    let lane = column + 5 * row
                    let target = row + 5 * ((2 * column + 3 * row) % 5)
                    moved[target] = Self.rotate(lanes[lane] ^ change, by: Self.rotation[lane])
                }
            }
            for rowStart in stride(from: 0, to: 25, by: 5) {
                for column in 0..<5 {
                    let next = moved[rowStart + (column + 1) % 5]
                    let following = moved[rowStart + (column + 2) % 5]
                    lanes[rowStart + column] = moved[rowStart + column] ^ (~next & following)
                }
            }
            lanes[0] ^= round
        }
    }
}
