import Foundation

@main
struct InsertionChecks {
    static func main() {
        func route(trust: Bool = true, app: Bool = true, secure: Bool = false,
                   window: Bool? = true, field: Bool? = true, missing: Bool = false) -> InsertionRoute {
            InsertionRoute.resolve(trusted: trust, sameApp: app, secure: secure, sameWindow: window,
                                   sameField: field, bothFieldsMissing: missing)
        }
        precondition(route() == .paste)
        precondition(route(field: nil, missing: true) == .paste)
        precondition(route(trust: false) == .copy("Enable Accessibility"))
        precondition(route(app: false) == .copy("Destination changed"))
        precondition(route(window: false) == .copy("Destination changed"))
        precondition(route(field: false) == .copy("Couldn’t confirm the cursor"))
        precondition(route(field: nil) == .copy("Couldn’t confirm the cursor"))
        precondition(route(window: nil, field: nil, missing: true) == .copy("Couldn’t confirm the cursor"))
        precondition(route(secure: true, field: nil, missing: true) == .secure)
        precondition(route(trust: false, secure: true) == .secure)
        let paste = PasteVerification(selection: NSRange(location: 10, length: 6), text: " Café 👍")
        let ending = NSRange(location: 10 + " Café 👍".utf16.count, length: 0)
        precondition(paste.insertedRange.length == " Café 👍".utf16.count)
        precondition(!paste.matches(caret: paste.selection, insertedText: paste.text))
        precondition(!paste.matches(caret: ending, insertedText: "different"))
        precondition(!paste.matches(caret: ending, insertedText: nil))
        precondition(paste.matches(caret: ending, insertedText: paste.text))
        let vocabulary = WorkVocabulary(WorkVocabulary.defaults)
        precondition(vocabulary.apply(to: "a whisper flow subscription in WiSpr Flow")
                     == "a Wispr Flow subscription in Wispr Flow")
        precondition(vocabulary.apply(to: "Cloud Code and claude code") == "Cloud Code and Claude Code")
        precondition(WorkVocabulary("").apply(to: "a whisper flow subscription") == "a whisper flow subscription")
        precondition(vocabulary.prompt.contains("TraceGains") && !vocabulary.prompt.contains("Trayskine"))
        precondition(vocabulary.apply(to: "the Trayskine’s document compare tool") == "the TraceGains document compare tool")
        precondition(vocabulary.apply(to: "Trace Gains and tracegains") == "TraceGains and TraceGains")
        precondition(vocabulary.apply(to: "we traced the gains separately") == "we traced the gains separately")
        let exact = WorkVocabulary("gains -> GAINS, Trace Gains -> TraceGains, Don -> Dawn")
        precondition(exact.apply(to: "Don’t change Don's trace gains or regains.") == "Don’t change Dawn's TraceGains or regains.")
        let chain = WorkVocabulary("A -> B, B -> C")
        precondition(chain.apply(to: "A and B") == "B and C")
        print("Insertion routing and vocabulary checks passed.")
    }
}
