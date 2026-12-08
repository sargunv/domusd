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
          if entity.has(.number) {
            NumberControl(entity: entity)
          }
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
              format: { ($0 / 100).formatted(.percent.precision(.fractionLength(0))) },
              minimumSymbol: "sun.min",
              maximumSymbol: "sun.max"
            ) { value in
              Task { await model.setBrightness(entity, percent: value) }
            }
          }
          if entity.has(.colorTemp) {
            let meta = entity.traitMeta?.additionalProperties[TraitKind.colorTemp.rawValue]
            let lower = meta?.min ?? 2000
            let upper = meta?.max ?? 6500
            let step = meta?.step ?? 50
            LevelSlider(
              title: "Color Temperature",
              value: model.intent(entity, .colorTemp) ?? entity.colorTemperature.current ?? 2700,
              // A device's own limits, unless they can't make a slider.
              range: lower.isFinite && upper.isFinite && lower < upper
                ? lower...upper : 2000...6500,
              step: step.isFinite && step > 0 ? step : 50,
              format: {
                Measurement(value: $0, unit: UnitTemperature.kelvin).formatted(
                  .measurement(
                    width: .abbreviated, usage: .asProvided,
                    numberFormatStyle: .number.precision(.fractionLength(0)).grouping(.never)))
              },
              minimumSymbol: "flame",
              maximumSymbol: "snowflake"
            ) { value in
              Task { await model.setColorTemperature(entity, kelvin: value) }
            }
          }
        }
        .disabled(model.isReturningToAuto(entity))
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
              Text(reading.formattedValue(temperatureUnit: model.temperatureUnit))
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
            .disabled(model.isChanging(entity) || model.isReturningToAuto(entity))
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

/// A slider that shows its value while dragging and sends it on release, or
/// right away when it changes without a drag, as with VoiceOver.
private struct LevelSlider: View {
  let title: LocalizedStringKey
  let value: Double
  let range: ClosedRange<Double>
  let step: Double
  let format: (Double) -> String
  let minimumSymbol: String
  let maximumSymbol: String
  let onCommit: (Double) -> Void

  /// The value being picked, until `value` catches up.
  @State private var draft: Double?
  @State private var isEditing = false

  var body: some View {
    let shown = draft ?? value.clamped(to: range)
    VStack(alignment: .leading) {
      LabeledContent(title) {
        Text(format(shown)).monospacedDigit()
      }
      // The slider reads out the same title and value.
      .accessibilityHidden(true)
      // A continuous slider, rounded to `step` here: a stepped Slider draws
      // a tick for every step, which is noise across a hundred values.
      Slider(
        value: Binding(
          get: { shown },
          set: { newValue in
            let stepped = ((newValue / step).rounded() * step).clamped(to: range)
            guard stepped != shown else { return }
            draft = stepped
            if !isEditing { onCommit(stepped) }
          }),
        in: range
      ) {
        Text(title)
      } minimumValueLabel: {
        Image(systemName: minimumSymbol).accessibilityHidden(true)
      } maximumValueLabel: {
        Image(systemName: maximumSymbol).accessibilityHidden(true)
      } onEditingChanged: { editing in
        isEditing = editing
        if !editing, let draft, draft != value {
          onCommit(draft)
        }
      }
      .accessibilityValue(format(shown))
    }
    .onChange(of: value) {
      if !isEditing { draft = nil }
    }
  }
}

/// A `number` entity's value: a stepper for exact steps, and a slider that
/// sends its value on release.
private struct NumberControl: View {
  let entity: Entity
  @Environment(HomeModel.self) private var model
  /// The value being dragged to, until the model catches up.
  @State private var draft: Double?
  @State private var isEditing = false

  var body: some View {
    let settings = entity.numberSettings
    let value = settings.snap(
      model.intent(entity, .number) ?? entity.number.current ?? settings.range.lowerBound)
    let shown = draft ?? value
    let format = { (number: Double) in number.formatted(withUnit: settings.unit) }
    Stepper(
      value: Binding(
        get: { shown },
        set: { commit(settings.snap($0)) }
      ),
      in: settings.range,
      step: settings.step
    ) {
      LabeledContent(TraitKind.number.label) {
        Text(format(shown))
          .monospacedDigit()
          .contentTransition(.numericText(value: shown))
      }
    }
    .accessibilityValue(format(shown))
    // A continuous slider, snapped to steps here: a stepped Slider draws a
    // tick for every step.
    Slider(
      value: Binding(
        get: { shown },
        set: { newValue in
          let stepped = settings.snap(newValue)
          guard stepped != shown else { return }
          draft = stepped
          // Without a drag, as with VoiceOver, send right away.
          if !isEditing { commit(stepped) }
        }),
      in: settings.range
    ) {
      Text(TraitKind.number.label)
    } minimumValueLabel: {
      Text(format(settings.range.lowerBound))
        .font(.caption)
        .foregroundStyle(.secondary)
        .accessibilityHidden(true)
    } maximumValueLabel: {
      Text(format(settings.range.upperBound))
        .font(.caption)
        .foregroundStyle(.secondary)
        .accessibilityHidden(true)
    } onEditingChanged: { editing in
      isEditing = editing
      if !editing, let draft, draft != value {
        commit(draft)
      }
    }
    .accessibilityValue(format(shown))
    .onChange(of: value) {
      if !isEditing { draft = nil }
    }
  }

  private func commit(_ value: Double) {
    draft = value
    Task {
      await model.setNumber(entity, value: value)
      if !isEditing { draft = nil }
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
