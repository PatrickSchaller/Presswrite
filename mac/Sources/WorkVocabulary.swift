import Foundation

struct WorkVocabulary: Sendable {
    private static let previousDefaults = "Wispr Flow, Claude Code, agentic coding"
    private static let codingDefaults = previousDefaults + ", pull request, deployment, rollback"
    static let defaults = codingDefaults + ", Trace Gains -> TraceGains, Trayskine's -> TraceGains"

    static var current: String {
        get {
            guard let saved = UserDefaults.standard.string(forKey: "workVocabulary"),
                  saved != previousDefaults, saved != codingDefaults else { return defaults }
            return saved
        }
        set { UserDefaults.standard.set(newValue.trimmingCharacters(in: .whitespacesAndNewlines), forKey: "workVocabulary") }
    }

    let prompt: String
    private let repairs: [String: String]
    private let pattern: NSRegularExpression?
    private let correctsWisprFlow: Bool
    private static let separators = CharacterSet(charactersIn: ",").union(.newlines)
    private static let wisprBilling = try! NSRegularExpression(
        pattern: #"\bwhisper\s*flow(?=\s+(?:subscription|plan|account|app)\b)"#,
        options: .caseInsensitive)

    init(_ settings: String) {
        var terms: [String] = []
        var repairs: [String: String] = [:]
        for item in settings.components(separatedBy: Self.separators) {
            let parts = item.components(separatedBy: "->").map { $0.trimmingCharacters(in: .whitespaces) }
            guard (1...2).contains(parts.count), let spelling = parts.last,
                  spelling.rangeOfCharacter(from: .alphanumerics) != nil else { continue }
            if !terms.contains(spelling) { terms.append(spelling) }

            if parts.count == 2, parts[0].rangeOfCharacter(from: .alphanumerics) != nil {
                repairs[Self.key(parts[0])] = spelling
            }
            // Keep each preferred spelling too, even if the entry was an alias.
            if spelling.contains(where: { $0.isUppercase }) {
                let key = Self.key(spelling)
                if repairs[key] == nil { repairs[key] = spelling }
            }
        }
        prompt = terms.joined(separator: ", ")
        self.repairs = repairs
        correctsWisprFlow = terms.contains("Wispr Flow")

        // Prefer the longest phrase and apply all matches against the same
        // original transcript. This avoids chaining one correction into another.
        let options = repairs.keys.sorted { ($0.count, $0) > ($1.count, $1) }.map { phrase in
            phrase.split(separator: " ").map {
                NSRegularExpression.escapedPattern(for: String($0)).replacingOccurrences(of: "'", with: "['’]")
            }.joined(separator: #"\h+"#)
        }
        let alternatives = options.joined(separator: "|")
        pattern = options.isEmpty ? nil : try? NSRegularExpression(
            pattern: #"(?<![\w-])(?:"# + alternatives + #")(?![\w-]|['’](?:t|re|ve|ll|d|m)\b)"#,
            options: .caseInsensitive)
    }

    func apply(to transcript: String) -> String {
        let range = NSRange(transcript.startIndex..., in: transcript)
        let result = NSMutableString(string: transcript)
        if let pattern {
            for match in pattern.matches(in: transcript, range: range).reversed() {
                guard let original = Range(match.range, in: transcript),
                      let spelling = repairs[Self.key(String(transcript[original]))] else { continue }
                result.replaceCharacters(in: match.range, with: spelling)
            }
        }
        let corrected = result as String
        if correctsWisprFlow {
            // Billing context distinguishes the brand from ordinary words.
            return Self.wisprBilling.stringByReplacingMatches(in: corrected,
                range: NSRange(corrected.startIndex..., in: corrected), withTemplate: "Wispr Flow")
        }
        return corrected
    }

    private static func key(_ text: String) -> String {
        text.lowercased().replacingOccurrences(of: "’", with: "'")
            .split(whereSeparator: \.isWhitespace).joined(separator: " ")
    }
}
