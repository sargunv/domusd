import DomusKit
import SwiftUI

struct HomeView: View {
  @Environment(HomeModel.self) private var model
  @State private var query = ""

  var body: some View {
    NavigationStack {
      List {
        ForEach(filteredRooms) { room in
          Section(room.name) {
            ForEach(room.entities) { entity in
              EntityRow(entity: entity)
            }
          }
        }
      }
      .navigationTitle("Home")
      .navigationDestination(for: String.self) { id in
        EntityDetailView(entityID: id)
      }
      .searchable(text: $query, prompt: "Search Devices")
      .refreshable { await model.load() }
      .overlay { overlay }
      .toolbar {
        ToolbarItem(placement: .topBarTrailing) {
          LiveIndicator(isLive: model.isLive)
        }
        // A status icon, not a button: no glass platter.
        .sharedBackgroundVisibility(.hidden)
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
      .foregroundStyle(isLive ? Color.green : Color.secondary)
      .symbolEffect(.variableColor.iterative, options: .nonRepeating, value: isLive)
      .accessibilityLabel(isLive ? "Live updates on" : "Live updates paused")
  }
}

/// A device's row: a link to its details and, beside it rather than inside
/// it, its power switch, so VoiceOver can reach each on its own.
struct EntityRow: View {
  let entity: Entity
  @Environment(HomeModel.self) private var model
  @Environment(\.dynamicTypeSize) private var dynamicTypeSize

  var body: some View {
    // At accessibility sizes the name needs the full width; put the switch below it.
    let layout =
      dynamicTypeSize.isAccessibilitySize
      ? AnyLayout(VStackLayout(alignment: .leading))
      : AnyLayout(HStackLayout())
    layout {
      NavigationLink(value: entity.id) {
        Label {
          VStack(alignment: .leading, spacing: 2) {
            Text(entity.name)
            Text(status)
              .font(.subheadline)
              .foregroundStyle(.secondary)
          }
        } icon: {
          Image(systemName: entity.symbolName)
            .symbolVariant(isLit ? .fill : .none)
            .foregroundStyle(isLit ? Color(.lit) : Color.secondary)
        }
      }
      if entity.has(.switchable) {
        Toggle(
          entity.name,
          isOn: Binding(
            get: { model.isOn(entity) },
            set: { on in Task { await model.setPower(entity, on: on) } }
          )
        )
        .labelsHidden()
        .disabled(model.isReturningToAuto(entity))
      }
    }
  }

  private var isLit: Bool {
    entity.has(.switchable) && model.isOn(entity)
  }

  private var status: String {
    if entity.has(.switchable) {
      let power = entity.power
      let on = model.isOn(entity)
      if power.pending != nil || on != power.reported && power.reported != nil {
        return on ? String(localized: "Turning On…") : String(localized: "Turning Off…")
      }
      guard power.current != nil else {
        return String(localized: "No Status")
      }
      if on, let brightness = model.intent(entity, .dimmable) ?? entity.brightness.current {
        return String(
          localized: "On · \((brightness / 100).formatted(.percent.precision(.fractionLength(0))))")
      }
      return on ? String(localized: "On") : String(localized: "Off")
    }
    let readings = entity.readings.prefix(2)
    guard !readings.isEmpty else { return String(localized: "No Data") }
    return readings.map {
      "\($0.label) \($0.formattedValue(temperatureUnit: model.temperatureUnit))"
    }.formatted(
      .list(type: .and, width: .narrow))
  }
}
