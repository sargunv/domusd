import DomusKit
import SwiftUI

struct HomeView: View {
  @Environment(HomeModel.self) private var model
  @State private var path: [String] = []
  @State private var query = ""
  @State private var isShowingSettings = false

  var body: some View {
    NavigationStack(path: $path) {
      List {
        ForEach(filteredRooms) { room in
          Section(room.name) {
            ForEach(room.entities) { entity in
              EntityRow(entity: entity) { path.append(entity.id) }
            }
          }
        }
      }
      .listStyle(.insetGrouped)
      .navigationTitle(model.homeName)
      .navigationDestination(for: String.self) { id in
        EntityDetailView(entityID: id)
      }
      .searchable(text: $query, prompt: "Search Devices")
      .refreshable { await model.load() }
      .overlay { overlay }
      .toolbar {
        ToolbarItem(placement: .topBarLeading) {
          LiveIndicator(isLive: model.isLive)
        }
        // A status icon, not a button: no glass platter.
        .sharedBackgroundVisibility(.hidden)
        ToolbarItem(placement: .topBarTrailing) {
          Button("Settings", systemImage: "gearshape") {
            isShowingSettings = true
          }
        }
      }
      .sheet(isPresented: $isShowingSettings) {
        SettingsView()
      }
      .alert(
        "Something Went Wrong",
        isPresented: Binding(
          get: { model.actionError != nil },
          set: { if !$0 { model.actionError = nil } }
        )
      ) {
        Button("OK", role: .cancel) {}
      } message: {
        Text(model.actionError ?? "")
      }
      .alert(
        "\(model.commandFailure?.entityName ?? "") didn't respond",
        isPresented: Binding(
          get: { model.commandFailure != nil },
          set: { if !$0 { model.commandFailure = nil } }
        ),
        presenting: model.commandFailure
      ) { _ in
        Button("OK", role: .cancel) {}
      } message: { failure in
        Text(failure.error)
      }
    }
    .task {
      if !model.hasLoaded { await model.load() }
    }
  }

  private var filteredRooms: [HomeModel.Room] {
    let query = query.trimmingCharacters(in: .whitespaces)
    guard !query.isEmpty else { return model.rooms }
    return model.rooms.compactMap { room in
      var room = room
      if !room.name.localizedStandardContains(query) {
        room.entities = room.entities.filter { $0.name.localizedStandardContains(query) }
      }
      return room.entities.isEmpty ? nil : room
    }
  }

  @ViewBuilder private var overlay: some View {
    if !model.hasLoaded {
      ProgressView()
    } else if model.entities.isEmpty, let error = model.loadError {
      ContentUnavailableView {
        Label("Can't Reach Your Home", systemImage: "wifi.exclamationmark")
      } description: {
        Text(error)
      } actions: {
        Button("Try Again") { Task { await model.load() } }
          .buttonStyle(.bordered)
      }
    } else if model.entities.isEmpty {
      ContentUnavailableView(
        "No Devices", systemImage: "house",
        description: Text("Entities you add to your configuration appear here.")
      )
    } else if filteredRooms.isEmpty {
      ContentUnavailableView.search(text: query)
    }
  }
}

/// Whether the change feed is connected, so updates arrive on their own.
private struct LiveIndicator: View {
  var isLive: Bool

  var body: some View {
    Image(systemName: isLive ? "dot.radiowaves.left.and.right" : "wifi.slash")
      .symbolRenderingMode(.hierarchical)
      .foregroundStyle(isLive ? Color.green : Color.secondary)
      .symbolEffect(.variableColor.iterative, options: .nonRepeating, value: isLive)
      .accessibilityLabel(isLive ? "Live updates on" : "Live updates paused")
  }
}

/// A device's row, linking to its details. A switch's row is its toggle,
/// labelled with the device's name and status. VoiceOver reads the row as
/// that one switch, with its details as an action.
struct EntityRow: View {
  let entity: Entity
  let showDetails: () -> Void
  @Environment(HomeModel.self) private var model
  @Environment(\.dynamicTypeSize) private var dynamicTypeSize

  var body: some View {
    if entity.has(.switchable) {
      NavigationLink(value: entity.id) {
        Toggle(isOn: power) { label }
          .disabled(model.isReturningToAuto(entity))
      }
      // The switch, its label and the link are one element, not three.
      .accessibilityElement(children: .ignore)
      .accessibilityLabel(entity.name)
      .accessibilityValue(statusText)
      .accessibilityAddTraits(.isToggle)
      .accessibilityRemoveTraits(.isButton)
      .accessibilityAction(.default) {
        guard !model.isReturningToAuto(entity) else { return }
        power.wrappedValue.toggle()
      }
      .accessibilityAction(named: "Show Details", showDetails)
    } else {
      NavigationLink(value: entity.id) { label }
    }
  }

  private var power: Binding<Bool> {
    Binding(
      get: { model.isOn(entity) },
      set: { on in Task { await model.setPower(entity, on: on) } }
    )
  }

  @ViewBuilder private var label: some View {
    // At accessibility sizes the name needs the width more than the icon.
    if dynamicTypeSize.isAccessibilitySize {
      title
    } else {
      Label {
        title
      } icon: {
        Image(systemName: entity.symbolName)
          .symbolVariant(isLit ? .fill : .none)
          .symbolRenderingMode(.hierarchical)
          .foregroundStyle(isLit ? Color.yellow : Color.secondary)
      }
    }
  }

  private var title: some View {
    VStack(alignment: .leading, spacing: 2) {
      Text(entity.name)
      status
        .font(.subheadline)
    }
  }

  private var isLit: Bool {
    entity.has(.switchable) && model.isOn(entity)
  }

  @ViewBuilder private var status: some View {
    if case .notResponding = model.powerStatus(entity), entity.has(.switchable) {
      Text("\(Image(systemName: "exclamationmark.triangle.fill")) \(statusText)")
        .foregroundStyle(.orange)
    } else {
      Text(statusText)
        .foregroundStyle(.secondary)
    }
  }

  private var statusText: String {
    guard entity.has(.switchable) else { return summary }
    switch model.powerStatus(entity) {
    case .changing(let on):
      return on ? String(localized: "Turning On…") : String(localized: "Turning Off…")
    case .notResponding:
      return String(localized: "Not Responding")
    case .settled:
      return settledPower
    }
  }

  private var settledPower: String {
    guard entity.power.current != nil else { return String(localized: "No Status") }
    let on = model.isOn(entity)
    if on, let brightness = model.intent(entity, .dimmable) ?? entity.brightness.current {
      return String(
        localized: "On · \((brightness / 100).formatted(.percent.precision(.fractionLength(0))))")
    }
    return on ? String(localized: "On") : String(localized: "Off")
  }

  private var summary: String {
    if entity.has(.number) {
      guard let value = model.intent(entity, .number) ?? entity.number.current else {
        return String(localized: "No Data")
      }
      return value.formatted(withUnit: entity.numberSettings.unit)
    }
    let readings = entity.readings.prefix(2)
    guard !readings.isEmpty else { return String(localized: "No Data") }
    return readings.map {
      "\($0.label) \($0.formattedValue(temperatureUnit: model.temperatureUnit))"
    }.formatted(.list(type: .and, width: .narrow))
  }
}
