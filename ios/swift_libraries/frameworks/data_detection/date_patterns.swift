// Finding dates and times in text and turning them into calendar events.
//
// Used by the matching entry point of this folder.
// Uses Foundation's calendar; the document's date and time zone anchor words like "tomorrow".
//
// Main parts, in order: the written forms, reading a day, reading a time, and the finder.

import Foundation

struct DatePatterns {
    private static let months = "January|February|March|April|May|June|July|August|September|October|November"
        + "|December|Jan|Feb|Mar|Apr|Jun|Jul|Aug|Sept|Sep|Oct|Nov|Dec"
    private static let weekdays = "Monday|Tuesday|Wednesday|Thursday|Friday|Saturday|Sunday"
    private static let clock =
        "(?:[01]?\\d|2[0-3])(?::[0-5]\\d)?[ ]?(?:[AaPp]\\.?[Mm]\\.?)|(?:[01]?\\d|2[0-3]):[0-5]\\d"

    private static var day: String {
        "\\d{4}-\\d{2}-\\d{2}"
            + "|(?:\(months))\\.?[ ]\\d{1,2}(?:st|nd|rd|th)?(?!\\d)(?:,?[ ]\\d{4})?"
            + "|\\d{1,2}(?:st|nd|rd|th)?[ ](?:\(months))\\b\\.?(?:[ ]\\d{4})?"
            + "|\\d{1,2}/\\d{1,2}/(?:\\d{4}|\\d{2})"
            + "|(?:next[ ])?(?:\(weekdays))|today|tonight|tomorrow"
    }

    private let calendar: Calendar
    private let zone: TimeZone
    private let givenZone: TimeZone?
    private let anchor: Date
    private let monthFirst: Bool

    init(options: DataDetector.Options) {
        zone = options.documentTimeZone ?? .current
        givenZone = options.documentTimeZone
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = zone
        self.calendar = calendar
        anchor = options.documentDate ?? Date()
        monthFirst = (options.documentRegion?.identifier ?? "US") == "US"
    }

    private func numbers(in text: String) -> [Int] {
        text.split { !$0.isNumber }.compactMap { Int($0) }
    }

    private func month(named text: String) -> Int? {
        let starts = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"]
        let lowered = text.lowercased()
        return starts.firstIndex { lowered.contains($0) }.map { $0 + 1 }
    }

    private func components(for written: String) -> DateComponents? {
        let lowered = written.lowercased()
        let base = calendar.dateComponents([.year, .month, .day, .weekday], from: anchor)
        func shifted(by days: Int) -> DateComponents? {
            calendar.date(byAdding: .day, value: days, to: anchor).map {
                calendar.dateComponents([.year, .month, .day], from: $0)
            }
        }
        if lowered == "today" || lowered == "tonight" {
            return shifted(by: 0)
        }
        if lowered == "tomorrow" {
            return shifted(by: 1)
        }
        let names = ["sunday", "monday", "tuesday", "wednesday", "thursday", "friday", "saturday"]
        if let index = names.firstIndex(where: { lowered.hasSuffix($0) }), let today = base.weekday {
            var ahead = (index + 1 - today + 7) % 7
            if ahead == 0 && lowered.hasPrefix("next") {
                ahead = 7
            }
            return shifted(by: ahead)
        }
        let found = numbers(in: written)
        var result = DateComponents()
        if written.contains("-"), found.count == 3 {
            (result.year, result.month, result.day) = (found[0], found[1], found[2])
        } else if written.contains("/"), found.count == 3 {
            result.year = found[2] < 100 ? 2000 + found[2] : found[2]
            result.month = monthFirst ? found[0] : found[1]
            result.day = monthFirst ? found[1] : found[0]
        } else if let month = month(named: written), let first = found.first {
            result.month = month
            result.day = first
            result.year = found.count > 1 ? found[1] : base.year
        } else {
            return nil
        }
        guard let month = result.month, let day = result.day, (1...12).contains(month), (1...31).contains(day) else {
            return nil
        }
        return result
    }

    private func time(for written: String) -> (hour: Int, minute: Int)? {
        let found = numbers(in: written)
        guard var hour = found.first else { return nil }
        let minute = found.count > 1 ? found[1] : 0
        let lowered = written.lowercased()
        if lowered.contains("p"), hour < 12 {
            hour += 12
        } else if lowered.contains("a"), hour == 12 {
            hour = 0
        }
        return (hour, minute)
    }

    private func event(day: String?, start: String?, end: String?) -> DataDetector.Match.SemanticDetails? {
        let dayParts = day.flatMap { components(for: $0) }
        if day != nil && dayParts == nil {
            return nil
        }
        let base = dayParts ?? calendar.dateComponents([.year, .month, .day], from: anchor)
        func moment(_ written: String?) -> Date? {
            var parts = base
            if let written {
                guard let time = time(for: written) else { return nil }
                (parts.hour, parts.minute) = (time.hour, time.minute)
            } else {
                parts.hour = 12
            }
            return calendar.date(from: parts)
        }
        guard let startDate = moment(start) else { return nil }
        var endDate = end.flatMap { moment($0) }
        if let close = endDate, close < startDate {
            endDate = calendar.date(byAdding: .day, value: 1, to: close)
        }
        return .calendarEvent(.init(
            allDay: start == nil, startDate: startDate, startTimeZone: givenZone, endDate: endDate,
            endTimeZone: endDate == nil ? nil : givenZone))
    }

    func find(in text: NSString) -> [FoundPiece] {
        let clock = Self.clock
        let span = "(\(clock))(?:[ ]?(?:-|–|to|until)[ ]?(\(clock)))?"
        var found = TextPatterns.search(
            "(?<![\\w/.-])(\(Self.day))(?![\\w/-])(?:,?[ ](?:at[ ]|from[ ])?\(span))?", in: text, ignoringCase: true
        ) { piece in
            event(day: piece[1], start: piece[2], end: piece[3])
        }
        found += TextPatterns.search(
            "(?<![\\w:/.-])\(span)(?:[ ](?:on[ ])?(\(Self.day)))?(?![\\w:])", in: text, ignoringCase: true
        ) { piece in
            event(day: piece[3], start: piece[1], end: piece[2])
        }
        return found
    }
}
