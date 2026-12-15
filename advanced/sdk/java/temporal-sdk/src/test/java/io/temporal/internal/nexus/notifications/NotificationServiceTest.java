package io.temporal.internal.nexus.notifications;

import static io.temporal.internal.nexus.notifications.NotificationConversions.*;
import static org.junit.Assert.*;

import com.fasterxml.jackson.core.type.TypeReference;
import io.temporal.api.common.v1.Payload;
import io.temporal.common.converter.RawValue;
import io.temporal.failure.ApplicationFailure;
import java.util.Objects;
import org.junit.Test;

public class NotificationServiceTest {
  static final class Completion {
    public String message;

    Completion() {}

    Completion(String message) {
      this.message = message;
    }

    @Override
    public boolean equals(Object other) {
      return other instanceof Completion && Objects.equals(message, ((Completion) other).message);
    }

    @Override
    public int hashCode() {
      return Objects.hashCode(message);
    }
  }

  static final class SourceContext {
    public String workflowId;

    SourceContext() {}

    SourceContext(String workflowId) {
      this.workflowId = workflowId;
    }

    @Override
    public boolean equals(Object other) {
      return other instanceof SourceContext
          && Objects.equals(workflowId, ((SourceContext) other).workflowId);
    }

    @Override
    public int hashCode() {
      return Objects.hashCode(workflowId);
    }
  }

  private static final TypeReference<OnCompleteRequest<Completion, SourceContext>> REQUEST =
      new TypeReference<OnCompleteRequest<Completion, SourceContext>>() {};

  private static io.temporal.api.notificationservice.v1.OnCompleteRequest wire(Payload payload) {
    return fromPayload(payload, io.temporal.api.notificationservice.v1.OnCompleteRequest.class);
  }

  @Test
  public void successDecodesTheConcreteOutputAndSourceContextTypes() {
    OnCompleteRequest<Completion, SourceContext> model =
        OnCompleteRequest.<Completion, SourceContext>newBuilder()
            .setResult(OnCompleteRequestResult.success(new Completion("completed")))
            .setSourceContext(new SourceContext("workflow-id"))
            .build();
    Payload payload = toPayload(model);

    io.temporal.api.notificationservice.v1.OnCompleteRequest wire = wire(payload);
    assertEquals(
        io.temporal.api.notificationservice.v1.OnCompleteRequest.ResultCase.SUCCESS,
        wire.getResultCase());
    assertEquals(new Completion("completed"), fromPayload(wire.getSuccess(), Completion.class));

    OnCompleteRequest<Completion, SourceContext> decoded = fromPayload(payload, REQUEST);
    assertEquals(OnCompleteRequestResult.Tag.SUCCESS, decoded.getResult().getTag());
    assertEquals(new Completion("completed"), decoded.getResult().getValue());
    assertEquals(new SourceContext("workflow-id"), decoded.getSourceContext());
  }

  @Test
  public void rawValueOutputKeepsTheSuccessPayloadUnconverted() {
    OnCompleteRequest<Completion, SourceContext> model =
        OnCompleteRequest.<Completion, SourceContext>newBuilder()
            .setResult(OnCompleteRequestResult.success(new Completion("completed")))
            .setSourceContext(new SourceContext("workflow-id"))
            .build();
    Payload payload = toPayload(model);
    io.temporal.api.notificationservice.v1.OnCompleteRequest wire = wire(payload);

    OnCompleteRequest<RawValue, SourceContext> raw =
        fromPayload(payload, new TypeReference<OnCompleteRequest<RawValue, SourceContext>>() {});
    assertTrue(raw.getResult().getValue() instanceof RawValue);
    RawValue output = (RawValue) raw.getResult().getValue();
    assertEquals(wire.getSuccess(), output.getPayload());
    assertEquals(new SourceContext("workflow-id"), raw.getSourceContext());
    assertEquals(wire, wire(toPayload(raw)));
  }

  @Test
  public void failureRoundTripsTheApplicationFailure() {
    OnCompleteRequest<Completion, SourceContext> model =
        OnCompleteRequest.<Completion, SourceContext>newBuilder()
            .setResult(
                OnCompleteRequestResult.failure(
                    ApplicationFailure.newFailure(
                        "operation failed", "CompletionFailure", "detail")))
            .setSourceContext(new SourceContext("workflow-id"))
            .build();
    Payload payload = toPayload(model);

    io.temporal.api.notificationservice.v1.OnCompleteRequest wire = wire(payload);
    assertEquals(
        io.temporal.api.notificationservice.v1.OnCompleteRequest.ResultCase.FAILURE,
        wire.getResultCase());
    assertEquals("operation failed", wire.getFailure().getMessage());

    OnCompleteRequest<Completion, SourceContext> decoded = fromPayload(payload, REQUEST);
    assertEquals(OnCompleteRequestResult.Tag.FAILURE, decoded.getResult().getTag());
    assertTrue(decoded.getResult().getValue() instanceof ApplicationFailure);
    ApplicationFailure failure = (ApplicationFailure) decoded.getResult().getValue();
    assertEquals("operation failed", failure.getOriginalMessage());
    assertEquals("CompletionFailure", failure.getType());
    assertEquals("detail", failure.getDetails().get(String.class));
    assertEquals(new SourceContext("workflow-id"), decoded.getSourceContext());
  }

  @Test
  public void missingResultIsRejected() {
    Payload withoutResult =
        toPayload(
            io.temporal.api.notificationservice.v1.OnCompleteRequest.newBuilder()
                .setSourceContext(toPayload(new SourceContext("workflow-id")))
                .build());
    Throwable decodeFailure = conversionFailure(() -> fromPayload(withoutResult, REQUEST));
    assertTrue(decodeFailure instanceof IllegalArgumentException);
    assertEquals("missing required field OnCompleteRequest.result", decodeFailure.getMessage());

    for (OnCompleteRequestResult<Completion> result :
        java.util.Arrays.asList(null, OnCompleteRequestResult.<Completion>failure(null))) {
      OnCompleteRequest<Completion, SourceContext> model =
          OnCompleteRequest.<Completion, SourceContext>newBuilder().setResult(result).build();
      Throwable encodeFailure = conversionFailure(() -> toPayload(model));
      assertTrue(encodeFailure instanceof IllegalStateException);
      assertEquals("missing required field OnCompleteRequest.result", encodeFailure.getMessage());
    }
  }

  @Test
  public void absentSourceContextIsNotEncodedAsANullPayload() {
    OnCompleteRequest<Completion, SourceContext> model =
        OnCompleteRequest.<Completion, SourceContext>newBuilder()
            .setResult(OnCompleteRequestResult.success(new Completion("completed")))
            .build();
    Payload payload = toPayload(model);

    assertFalse(wire(payload).hasSourceContext());
    OnCompleteRequest<Completion, SourceContext> decoded = fromPayload(payload, REQUEST);
    assertEquals(new Completion("completed"), decoded.getResult().getValue());
    assertNull(decoded.getSourceContext());
  }

  @Test
  public void nullOutputIsEncodedAsANullPayload() {
    OnCompleteRequest<Completion, SourceContext> model =
        OnCompleteRequest.<Completion, SourceContext>newBuilder()
            .setResult(OnCompleteRequestResult.<Completion>success(null))
            .setSourceContext(new SourceContext("workflow-id"))
            .build();
    Payload payload = toPayload(model);

    io.temporal.api.notificationservice.v1.OnCompleteRequest wire = wire(payload);
    assertTrue(wire.hasSuccess());
    assertEquals("binary/null", wire.getSuccess().getMetadataOrThrow("encoding").toStringUtf8());
    OnCompleteRequest<Completion, SourceContext> decoded = fromPayload(payload, REQUEST);
    assertEquals(OnCompleteRequestResult.Tag.SUCCESS, decoded.getResult().getTag());
    assertNull(decoded.getResult().getValue());
    assertEquals(new SourceContext("workflow-id"), decoded.getSourceContext());
  }

  @Test
  public void emptyResponseRoundTrips() {
    Payload payload = toPayload(OnCompleteResponse.newBuilder().build());

    assertEquals(
        io.temporal.api.notificationservice.v1.OnCompleteResponse.getDefaultInstance(),
        fromPayload(payload, io.temporal.api.notificationservice.v1.OnCompleteResponse.class));
    assertNotNull(fromPayload(payload, OnCompleteResponse.class));
  }

  // The SDK converts the result of a Nexus handler outside a user converter scope.
  @Test
  void emptyResponseConvertsOutsideTheUserConverterScope() {
    Payload payload = CONVERTER.toPayload(OnCompleteResponse.newBuilder().build()).get();

    assertEquals(
        io.temporal.api.notificationservice.v1.OnCompleteResponse.getDefaultInstance(),
        fromPayload(payload, io.temporal.api.notificationservice.v1.OnCompleteResponse.class));
    assertNotNull(
        CONVERTER.fromPayload(payload, OnCompleteResponse.class, OnCompleteResponse.class));
  }

  @Test
  void requestNeedsTheUserConverterScope() {
    OnCompleteRequest<Completion, SourceContext> model =
        OnCompleteRequest.<Completion, SourceContext>newBuilder()
            .setResult(OnCompleteRequestResult.success(new Completion("completed")))
            .build();

    assertInstanceOf(
        IllegalStateException.class, conversionFailure(() -> CONVERTER.toPayload(model)));
  }
}
