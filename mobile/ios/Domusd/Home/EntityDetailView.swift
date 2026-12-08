import DomusKit
import SwiftUI

struct EntityDetailView: View {
  let entityID: String
  @Environment(HomeModel.self) private var model

  var body: some View {
    if let entity = model.entity(id: entityID) {
      EntityForm(entity: entity)
    } else {
      ContentUnavailableView("Device Not Found", systemImage: "questionmark.square.dashed")
    }
  }
}

private struct EntityForm: View {
  let entity: Entity
  @Environment(HomeModel.self) private var model

  var body: some View {
    Form {
      if entity.isControllable {
        Section("Controls") {
          if entity.has(.switchable) {
            Toggle(
              "Power",
              isOn: Binding(
                get: { model.isOn(entity) },
                set: { on in Task { await model.setPower(entity, on: on) } }
              )
            )
          }
          if entity.has(.dimmable) {
            LevelSlider(
              title: "Brightness",
              value: model.intent(entity, .dimmable) ?? entity.brightness.current ?? 0,
              range: 0...100,
              step: 1,
              format: { "\($0.formatted(.number.precision(.fractionLength(0))))%" },
              minimumSymbol: "sun.min",
              maximumSymbol: "sun.max"
            ) { value in
              Task { await model.setBrightness(entity, percent: value) }
            }
          }
          if entity.has(.colorTemp) {
            let meta = entity.traitMeta?.additionalProperties[TraitKind.colorTemp.rawValue]
            LevelSlider(
              title: "Color Temperature",
              value: model.intent(entity, .colorTemp) ?? entity.colorTemperature.current ?? 2700,
              range: (meta?.min ?? 2000)...(meta?.max ?? 6500),
              step: meta?.step ?? 50,
              format: {
                "\($0.formatted(.number.precision(.fractionLength(0)).grouping(.never))) K"
              },
              minimumSymbol: "flame",
              maximumSymbol: "snowflake"
            ) { value in
              Task { await model.setColorTemperature(entity, kelvin: value) }
            }
          }
        }
      }

      Section("Status") {
        let readings = entity.readings
        if readings.isEmpty {
          Text("The device hasn't reported anything yet.")
            .foregroundStyle(.secondary)
        }
        ForEach(readings) { reading in
          LabeledContent(reading.label) {
            HStack(spacing: 4) {
              if reading.quality != .ok {
                Image(systemName: "exclamationmark.triangle.fill")
                  .foregroundStyle(.orange)
                  .accessibilityLabel(reading.quality == .stale ? "Stale" : "Unavailable")
              }
              Text(reading.formattedValue)
            }
          }
        }
      }

      if !entity.activeLeases.isEmpty {
        Section {
          ForEach(entity.activeLeases, id: \.id) { lease in
            LeaseRow(lease: lease)
          }
          if entity.activeLeases.contains(where: { $0.owner == HomeModel.leaseOwner }) {
            Button("Return to Auto") {
              Task { await model.returnToAuto(entity) }
            }
          }
        } header: {
          Text("Overrides")
        } footer: {
          Text(
            "The strongest override wins: manual changes beat the steward, which beats automations."
          )
        }
      }
    }
    .navigationTitle(entity.name)
    .navigationBarTitleDisplayMode(.inline)
    .refreshable { await model.load() }
  }
}

/// A slider that shows its value while dragging and sends it on release.
private struct LevelSlider: View {
  let title: LocalizedStringKey
  let value: Double
  let range: ClosedRange<Double>
  let step: Double
  let format: (Double) -> String
  let minimumSymbol: String
  let maximumSymbol: String
  let onCommit: (Double) -> Void

  @State private var draft: Double?

  var body: some View {
    let shown = draft ?? value.clamped(to: range)
    VStack(alignment: .leading) {
      LabeledContent(title) {
        Text(format(shown)).monospacedDigit()
      }
      // A continuous slider, rounded to `step` here: a stepped Slider draws
      // a tick for every step, which is noise across a hundred values.
      Slider(
        value: Binding(
          get: { shown }, set: { draft = (($0 / step).rounded() * step).clamped(to: range) }),
        in: range
      ) {
        Text(title)
      } minimumValueLabel: {
        Image(systemName: minimumSymbol)
      } maximumValueLabel: {
        Image(systemName: maximumSymbol)
      } onEditingChanged: { editing in
        if !editing, let draft {
          onCommit(draft)
          self.draft = nil
        }
      }
      .accessibilityValue(format(shown))
    }
  }
}

private struct LeaseRow: View {
  let lease: Lease

  var body: some View {
    VStack(alignment: .leading, spacing: 4) {
      HStack {
        Text(lease.traitKind.label)
        Spacer()
        Text(lease.priority.label)
          .font(.caption.weight(.medium))
          .padding(.horizontal, 8)
          .padding(.vertical, 2)
          .background(.fill.tertiary, in: .capsule)
      }
      Text(lease.reason)
        .font(.subheadline)
        .foregroundStyle(.secondary)
      Group {
        if let expiresAt = lease.expiresAt {
          Text("\(lease.owner) · until \(expiresAt, style: .time)")
        } else {
          Text(lease.owner)
        }
      }
      .font(.caption)
      .foregroundStyle(.secondary)
    }
    .accessibilityElement(children: .combine)
  }
}

extension Comparable {
  fileprivate func clamped(to range: ClosedRange<Self>) -> Self {
    min(max(self, range.lowerBound), range.upperBound)
  }
}
