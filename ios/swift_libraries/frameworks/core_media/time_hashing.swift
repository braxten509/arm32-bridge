// Lets equal media times and ranges be used as dictionary keys.
//
// Used by games that group or look up media items by time.
// Uses CoreMedia's time flags and Swift's Hasher.
//
// Main parts, in order: media times and media time ranges.

@_exported import CoreMedia

extension CMTime: @retroactive Hashable {
    public func hash(into hasher: inout Hasher) {
        if !isNumeric || timescale <= 0 {
            if CMTimeCompare(self, .negativeInfinity) == 0 {
                hasher.combine(0)
            } else if CMTimeCompare(self, .positiveInfinity) == 0 {
                hasher.combine(1)
            } else if CMTimeCompare(self, .indefinite) == 0 {
                hasher.combine(2)
            } else {
                hasher.combine(3)
            }
            return
        }

        let scale = UInt64(timescale)
        var divisor = scale
        var remainder = value.magnitude % scale
        while remainder != 0 {
            let next = divisor % remainder
            divisor = remainder
            remainder = next
        }

        hasher.combine(epoch)
        hasher.combine(value / Int64(divisor))
        hasher.combine(scale / divisor)
    }
}

extension CMTimeRange: @retroactive Hashable {
    public func hash(into hasher: inout Hasher) {
        hasher.combine(start)
        hasher.combine(duration)
    }
}
