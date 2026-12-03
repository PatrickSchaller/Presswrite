import Foundation

@main
struct CleanupChecks {
    static func main() {
        let traceGains = "Okay, well, I'm gonna say some more things. Hopefully this time you can see TraceGains as its own thing. And also I need to remind me on "
        let reminder = traceGains + "Thursday. No, I mean Wednesday to... Check my task."
        let revisedReminder = traceGains + "Wednesday to... Check my task."
        let cases = [
            ("Um, please do not ship it.", "Please do not ship it."),
            ("Uh. please check the draft.", "Please check the draft."),
            ("I actually enjoyed the review.", "I actually enjoyed the review."),
            ("Meet Tuesday, actually, Thursday at noon.", "Meet Thursday at noon."),
            ("Liam will review the pull request on Tuesday. Actually, make that Thursday.",
             "Liam will review the pull request on Thursday."),
            ("Tuesday, actually, make that Thursday", "Thursday"),
            ("Liam will review the pull request on Tuesday, I meant Thursday.",
             "Liam will review the pull request on Thursday."),
            ("Meet Tuesday. I meant Thursday. Bring the draft.", "Meet Thursday. Bring the draft."),
            (reminder, revisedReminder),
            ("Put it on Thursday. No, I mean Wednesday.", "Put it on Wednesday."),
            ("The QA review is Thursday. No, I meant Wednesday at noon.", "The QA review is Wednesday at noon."),
            ("We met Thursday. No, I mean Wednesday was already full.",
             "We met Thursday. No, I mean Wednesday was already full."),
            ("We met on Tuesday. I meant Thursday was already full.",
             "We met on Tuesday. I meant Thursday was already full."),
            ("Monday—actually make that Friday at noon.", "Friday at noon."),
            ("Meet Sunday, make that Monday, actually, make that Friday.", "Meet Friday."),
            ("Tuesday. Actually, Thursday is a holiday.", "Tuesday. Actually, Thursday is a holiday."),
            ("Plan for Monday. Actually, make that decision Thursday.", "Plan for Monday. Actually, make that decision Thursday."),
            ("Tuesday. Actually, make that…", "Tuesday. Actually, make that…"),
            ("Meet Tuesday and Thursday.", "Meet Tuesday and Thursday."),
            ("Review the, the pull request and and send it.", "Review the pull request and send it."),
            (#"Type "and and" in the editor."#, #"Type "and and" in the editor."#),
            ("Um, uh.", ""),
            ("Uh-oh, the umami sample spilled.", "Uh-oh, the umami sample spilled."),
            ("   ", "")
        ]
        for (raw, expected) in cases {
            let actual = Cleanup.light(raw)
            precondition(actual == expected, "For “\(raw)” expected “\(expected)” and got “\(actual)”")
        }
        let restart = "I can ship on Monday. No wait, scratch that. Do not deploy until Priya approves."
        precondition(NaturalCleanup.needsModel(restart))
        precondition(NaturalCleanup.accepts("Do not deploy until Priya approves.", source: restart))
        precondition(!NaturalCleanup.accepts("Deploy once Priya approves.", source: restart))
        precondition(!NaturalCleanup.accepts("Do deploy until Priya approves.", source: restart))
        precondition(NaturalCleanup.accepts("Send 28 invoices.", source: "Send 18 invoices. Sorry, make that twenty-eight invoices."))
        precondition(NaturalCleanup.accepts("Send 28 invoices and keep the draft.",
                                            source: "Send 18 invoices. Sorry, make that 28 and and keep the draft."))
        precondition(!NaturalCleanup.accepts("Send 29 invoices.", source: "Send 18 invoices. Sorry, make that twenty-eight invoices."))
        precondition(NaturalCleanup.accepts("And keep the draft.", source: "And and keep the draft."))
        precondition(!NaturalCleanup.accepts("And keep the draft.", source: "And and keep the original draft."))
        precondition(!NaturalCleanup.needsModel("I actually need both Tuesday and Thursday."))
        precondition(!NaturalCleanup.needsModel(Cleanup.light(reminder)))
        precondition(!NaturalCleanup.accepts("The value is 12 5.", source: "The value is 12.5."))
        let quantity = "Send 18 invoices. Sorry, make that 28 and keep the draft."
        precondition(!NaturalCleanup.accepts("Send 28 and keep the draft.", source: quantity))
        let long = "First sentence. " + restart + " " + quantity + " Final sentence."
        precondition(NaturalCleanup.editRanges(in: long).map { String(long[$0]) } == ["I can ship on Monday. No wait, scratch that.", quantity])
        print("Passed \(cases.count) light cleanup cases and 14 natural cleanup checks")
    }
}
