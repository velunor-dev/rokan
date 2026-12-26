import RokanCore
import RokanKit
import SwiftUI

struct BenchRequest: Identifiable {
    enum Page { case confirm, progress, result(Int64), compare }
    let id = UUID()
    let connection: String
    let name: String
    let page: Page
    var previewNet = false
}

struct BenchFlow: View {
    let request: BenchRequest
    @Environment(AppModel.self) private var app
    @Environment(MonitorStore.self) private var monitor
    @Environment(\.dismiss) private var dismiss
    @State private var page: BenchRequest.Page

    init(request: BenchRequest) {
        self.request = request
        _page = State(initialValue: request.page)
    }

    var body: some View {
        let id = request.connection
        let entry = app.bench.snapshot[id]
        let title = L("ui-bench-title", ["name": request.name])
        Group {
            switch page {
            case .confirm:
                let _ = monitor.agentVersion
                let availability = app.bench.availability(id)
                switch availability {
                case .ready:
                    let options = app.bench.options(id, net: request.previewNet)
                    BenchConfirm(connection: id, title: title, options: options) { page = .progress }
                case .running:
                    progress(entry, title: title)
                default:
                    FormDialog(title: title, close: { dismiss() }, width: .benchmark) {
                        BenchUnavailable(action: BenchGroup.action(availability), connection: id)
                    } actions: {
                        Button(L("ui-close")) { dismiss() }.buttonStyle(RokanButtonStyle(kind: .secondary))
                    }
                }
            case .progress:
                progress(entry, title: title)
            case .result(let recordId):
                result(recordId)
            case .compare:
                BenchCompare(connection: id)
            }
        }
    }

    @ViewBuilder private func progress(_ entry: BenchEntry?, title: String) -> some View {
        switch entry?.state {
        case .running:
            if let entry {
                BenchProgress(title: title, entry: entry) { app.bench.cancel(request.connection) }
                    .onAppear { page = .progress }
            }
        case .done(let id):
            result(id)
        case .failed(let text):
            FormDialog(title: title, close: { dismiss() }, width: .benchmark) {
                ErrorText(text: text)
            } actions: {
                Button(L("ui-close")) { dismiss() }.buttonStyle(RokanButtonStyle(kind: .secondary))
            }
        case .cancelled, nil:
            Color.clear.onAppear { dismiss() }
        }
    }

    @ViewBuilder private func result(_ id: Int64) -> some View {
        let history = app.bench.history(request.connection)
        if let record = history.first(where: { $0.id == id }) {
            BenchResult(name: request.name, record: record, history: history) { page = .compare }
                .onAppear { page = .result(id) }
        } else {
            Color.clear.onAppear { dismiss() }
        }
    }
}

struct BenchConfirm: View {
    let connection: String
    let title: String
    @State var options: BenchOptions
    let started: () -> Void
    @Environment(AppModel.self) private var app
    @Environment(MonitorStore.self) private var monitor
    @Environment(SettingsStore.self) private var settings
    @Environment(\.dismiss) private var dismiss
    @State private var starting = false
    @State private var failure: String?

    var body: some View {
        let theme = settings.theme
        FormDialog(title: title, close: { dismiss() }) {
            Text(L(options.net ? "ui-bench-warning-net" : "ui-bench-warning")).font(Font(theme.font(.body)))
                .foregroundStyle(theme.color(.textSecondary)).fixedSize(horizontal: false, vertical: true)
            VStack(alignment: .leading, spacing: theme.spacing(0)) {
                Text(L("ui-bench-items")).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textSecondary))
                HStack(spacing: theme.spacing(3)) {
                    Toggle(L("ui-monitor-cpu"), isOn: $options.cpu)
                    Toggle(L("ui-monitor-memory"), isOn: $options.memory)
                    Toggle(L("ui-pin-disk"), isOn: $options.disk)
                    Toggle(L("ui-monitor-network"), isOn: $options.net)
                        .accessibilityIdentifier("bench-net")
                }
                .toggleStyle(RokanCheckbox())
            }
            VStack(alignment: .leading, spacing: theme.spacing(0)) {
                TextInput("ui-bench-dir", text: $options.dir, identifier: "bench-dir", mono: true)
                let space = monitor.availableSpace(connection: connection, directory: options.dir)
                let free = space.map { L("ui-bench-free", ["size": $0]) + " · " } ?? ""
                Text(free + L("ui-bench-dir-note")).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
            }
            .disabled(!options.disk)
            if let failure { ErrorText(text: failure) }
        } actions: {
            Button(L("ui-cancel")) { dismiss() }.buttonStyle(RokanButtonStyle(kind: .secondary))
            Button(L("ui-bench-start")) {
                guard !starting else { return }
                starting = true
                Task { [options] in
                    defer { starting = false }
                    do {
                        try await app.bench.start(connection, options: options)
                        started()
                    } catch BenchFailure.Busy {
                        failure = L("bench-busy")
                    } catch BenchFailure.Failed(let message) {
                        failure = message
                    } catch {
                        failure = L("bench-failed")
                    }
                }
            }
            .buttonStyle(RokanButtonStyle(kind: .primary))
            .keyboardShortcut(.defaultAction)
            .disabled(starting || !benchCanStart(options: options))
            .accessibilityIdentifier("bench-start")
        }
    }
}
