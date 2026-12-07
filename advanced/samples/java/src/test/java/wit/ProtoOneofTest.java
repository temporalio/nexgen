package wit;

import static org.junit.jupiter.api.Assertions.*;
import static wit.SdkConversions.*;

import com.fasterxml.jackson.core.type.TypeReference;
import io.temporal.api.common.v1.Payload;
import io.temporal.api.common.v1.Payloads;
import io.temporal.common.converter.DefaultDataConverter;
import io.temporal.failure.ApplicationFailure;
import java.util.*;
import org.junit.jupiter.api.Test;
import wit.protooneof.*;

class ProtoOneofTest {
  private static final java.lang.reflect.Type OUTCOME =
      new TypeReference<Outcome<String>>() {}.getType();

  @Test
  void protobufOneofsSelectAndDecodeTheCorrectCase() {
    Outcome<String> model =
        Outcome.<String>newBuilder().setValue(OutcomeValue.success("success")).build();
    Outcome<String> decoded =
        Outcome.fromProto(
            model.toProto(DefaultDataConverter.STANDARD_INSTANCE),
            DefaultDataConverter.STANDARD_INSTANCE,
            OUTCOME);
    assertEquals(OutcomeValue.Tag.SUCCESS, decoded.getValue().getTag());
    assertEquals("success", decoded.getValue().getValue());
    PauseActivityRequest request =
        PauseActivityRequest.newBuilder().setActivity(ActivitySelection.type("activity")).build();
    assertEquals(
        ActivitySelection.Tag.TYPE,
        PauseActivityRequest.fromProto(
                request.toProto(DefaultDataConverter.STANDARD_INSTANCE),
                DefaultDataConverter.STANDARD_INSTANCE,
                PauseActivityRequest.class)
            .getActivity()
            .getTag());
  }

  @Test
  void failureCaseRoundTripsThroughTheSdkConverter() {
    Outcome<String> model =
        Outcome.<String>newBuilder()
            .setValue(OutcomeValue.failure(ApplicationFailure.newFailure("boom", "Failure")))
            .build();
    Payload payload = toPayload(model);

    io.temporal.api.update.v1.Outcome wire =
        fromPayload(payload, io.temporal.api.update.v1.Outcome.class);
    assertEquals(io.temporal.api.update.v1.Outcome.ValueCase.FAILURE, wire.getValueCase());
    Outcome<String> decoded = fromPayload(payload, new TypeReference<Outcome<String>>() {});
    assertEquals(OutcomeValue.Tag.FAILURE, decoded.getValue().getTag());
    ApplicationFailure failure =
        assertInstanceOf(ApplicationFailure.class, decoded.getValue().getValue());
    assertEquals("boom", failure.getOriginalMessage());
  }

  @Test
  void genericListValueIsOnePayloadRatherThanASequenceOfArguments() {
    Outcome<List<Integer>> model =
        Outcome.<List<Integer>>newBuilder()
            .setValue(OutcomeValue.success(Arrays.asList(1, 2)))
            .build();
    Outcome<List<Integer>> decoded =
        Outcome.fromProto(
            model.toProto(DefaultDataConverter.STANDARD_INSTANCE),
            DefaultDataConverter.STANDARD_INSTANCE,
            new TypeReference<Outcome<List<Integer>>>() {}.getType());
    assertEquals(Arrays.asList(1, 2), decoded.getValue().getValue());
  }

  @Test
  void requiredOneofRejectsAnUnsetWireValue() {
    IllegalArgumentException error =
        assertThrows(
            IllegalArgumentException.class,
            () ->
                Outcome.fromProto(
                    io.temporal.api.update.v1.Outcome.getDefaultInstance(),
                    DefaultDataConverter.STANDARD_INSTANCE,
                    OUTCOME));
    assertEquals("missing required field Outcome.value", error.getMessage());
  }

  @Test
  void requiredOneofRejectsAMissingValueWhenEncoding() {
    for (OutcomeValue<String> value : Arrays.asList(null, OutcomeValue.<String>failure(null))) {
      Outcome<String> model = Outcome.<String>newBuilder().setValue(value).build();
      IllegalStateException error =
          assertThrows(
              IllegalStateException.class,
              () -> model.toProto(DefaultDataConverter.STANDARD_INSTANCE));
      assertEquals("missing required field Outcome.value", error.getMessage());
    }
  }

  @Test
  void payloadsCaseDecodesNoPayloadAsNullAndRejectsMoreThanOne() {
    Outcome<String> empty =
        Outcome.fromProto(
            io.temporal.api.update.v1.Outcome.newBuilder()
                .setSuccess(Payloads.getDefaultInstance())
                .build(),
            DefaultDataConverter.STANDARD_INSTANCE,
            OUTCOME);
    assertEquals(OutcomeValue.Tag.SUCCESS, empty.getValue().getTag());
    assertNull(empty.getValue().getValue());

    Payload value = toPayload("completed");
    IllegalArgumentException error =
        assertThrows(
            IllegalArgumentException.class,
            () ->
                Outcome.fromProto(
                    io.temporal.api.update.v1.Outcome.newBuilder()
                        .setSuccess(Payloads.newBuilder().addPayloads(value).addPayloads(value))
                        .build(),
                    DefaultDataConverter.STANDARD_INSTANCE,
                    OUTCOME));
    assertEquals("expected at most one payload in Outcome.success, found 2", error.getMessage());
  }

  @Test
  void optionalOneofRoundTripsUnsetAndSelectedCases() {
    for (ActivitySelection activity :
        Arrays.asList(null, ActivitySelection.id("activity-id"), ActivitySelection.type("type"))) {
      PauseActivityRequest model =
          PauseActivityRequest.newBuilder().setNamespace("namespace").setActivity(activity).build();
      Payload payload = toPayload(model);

      io.temporal.api.workflowservice.v1.PauseActivityRequest wire =
          fromPayload(payload, io.temporal.api.workflowservice.v1.PauseActivityRequest.class);
      PauseActivityRequest decoded = fromPayload(payload, PauseActivityRequest.class);
      if (activity == null) {
        assertEquals(
            io.temporal.api.workflowservice.v1.PauseActivityRequest.ActivityCase.ACTIVITY_NOT_SET,
            wire.getActivityCase());
        assertNull(decoded.getActivity());
      } else {
        assertEquals(
            activity.getValue(),
            activity.getTag() == ActivitySelection.Tag.ID ? wire.getId() : wire.getType());
        assertEquals(activity.getTag(), decoded.getActivity().getTag());
        assertEquals(activity.getValue(), decoded.getActivity().getValue());
      }
      assertEquals("namespace", decoded.getNamespace());
    }
  }
}
