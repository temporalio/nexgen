package wit;

import static org.junit.jupiter.api.Assertions.*;
import static wit.SdkConversions.*;

import com.fasterxml.jackson.core.type.TypeReference;
import io.temporal.api.common.v1.Payload;
import io.temporal.api.common.v1.Payloads;
import io.temporal.common.converter.DefaultDataConverter;
import java.util.*;
import org.junit.jupiter.api.Test;
import wit.protogeneric.*;

class ProtoGenericTest {
  @Test
  void transferConvertersUseTheSdkUserConverterScope() {
    PayloadBackedOutput<String> model =
        PayloadBackedOutput.<String>newBuilder().setDetails("value").build();
    PayloadBackedOutput.Converter converter = new PayloadBackedOutput.Converter();
    io.temporal.internal.nexus.system.SystemNexusConverterContext.withDataConverter(
        DefaultDataConverter.STANDARD_INSTANCE,
        () -> {
          Object wire = converter.toTransferType(model);
          PayloadBackedOutput<?> decoded =
              converter.fromTransferType(
                  wire, new TypeReference<PayloadBackedOutput<String>>() {}.getType());
          assertEquals("value", decoded.getDetails());
          return null;
        });
    assertThrows(IllegalStateException.class, () -> converter.toTransferType(model));
  }

  @Test
  void requiredGenericPayloadRetainsNull() {
    PayloadBackedOutput<Object> model =
        PayloadBackedOutput.<Object>newBuilder().setDetails(null).build();
    io.temporal.api.compute.v1.ComputeProvider wire =
        model.toProto(DefaultDataConverter.STANDARD_INSTANCE);
    assertTrue(wire.hasDetails());
    assertEquals("binary/null", wire.getDetails().getMetadataOrThrow("encoding").toStringUtf8());
    assertNull(
        PayloadBackedOutput.fromProto(
                wire, DefaultDataConverter.STANDARD_INSTANCE, PayloadBackedOutput.class)
            .getDetails());
  }

  @Test
  void missingRequiredGenericPayloadIsRejected() {
    IllegalArgumentException error =
        assertThrows(
            IllegalArgumentException.class,
            () ->
                PayloadBackedOutput.fromProto(
                    io.temporal.api.compute.v1.ComputeProvider.getDefaultInstance(),
                    DefaultDataConverter.STANDARD_INSTANCE,
                    PayloadBackedOutput.class));
    assertEquals("missing required field PayloadBackedOutput.details", error.getMessage());
  }

  @Test
  void nestedGenericsRetainTheirConcretePayloadTypes() {
    PayloadBackedEnvelope<String, List<Integer>> model =
        PayloadBackedEnvelope.<String, List<Integer>>newBuilder()
            .setProvider(PayloadBackedOutput.<String>newBuilder().setDetails("output").build())
            .setScaler(
                PayloadBackedContext.<List<Integer>>newBuilder()
                    .setDetails(Arrays.asList(1, 2))
                    .build())
            .build();
    Payload payload = toPayload(model);
    assertEquals(
        "temporal.api.compute.v1.ComputeConfigScalingGroup",
        payload.getMetadataOrThrow("messageType").toStringUtf8());

    PayloadBackedEnvelope<String, List<Integer>> decoded =
        fromPayload(payload, new TypeReference<PayloadBackedEnvelope<String, List<Integer>>>() {});
    assertEquals("output", decoded.getProvider().getDetails());
    assertEquals(Arrays.asList(1, 2), decoded.getScaler().getDetails());
    assertInstanceOf(Integer.class, decoded.getScaler().getDetails().get(0));
  }

  @Test
  void optionalPayloadsRoundTripAbsentAndPresentValues() {
    TypeReference<OptionalPayloads<String>> type = new TypeReference<OptionalPayloads<String>>() {};
    for (String details : Arrays.asList(null, "completed")) {
      Payload payload =
          toPayload(OptionalPayloads.<String>newBuilder().setDetails(details).build());

      io.temporal.api.failure.v1.CanceledFailureInfo wire =
          fromPayload(payload, io.temporal.api.failure.v1.CanceledFailureInfo.class);
      assertEquals(details != null, wire.hasDetails());
      assertEquals(details == null ? 0 : 1, wire.getDetails().getPayloadsCount());
      assertEquals(details, fromPayload(payload, type).getDetails());
    }
  }

  @Test
  void payloadsCarrierDecodesNoPayloadAsNullAndRejectsMoreThanOne() {
    Payload value = toPayload("completed");
    Payloads empty = Payloads.getDefaultInstance();
    Payloads two = Payloads.newBuilder().addPayloads(value).addPayloads(value).build();
    java.lang.reflect.Type type = new TypeReference<OptionalPayloads<String>>() {}.getType();

    assertNull(
        OptionalPayloads.fromProto(
                io.temporal.api.failure.v1.CanceledFailureInfo.newBuilder()
                    .setDetails(empty)
                    .build(),
                DefaultDataConverter.STANDARD_INSTANCE,
                type)
            .getDetails());
    IllegalArgumentException error =
        assertThrows(
            IllegalArgumentException.class,
            () ->
                OptionalPayloads.fromProto(
                    io.temporal.api.failure.v1.CanceledFailureInfo.newBuilder()
                        .setDetails(two)
                        .build(),
                    DefaultDataConverter.STANDARD_INSTANCE,
                    type));
    assertEquals(
        "expected at most one payload in OptionalPayloads.details, found 2", error.getMessage());
  }

  // The payload converter that the SDK selects depends on the runtime type. Each carrier must
  // decode a value with the encoding of its type argument and encode it with that encoding again.
  @Test
  void carriersKeepTheEncodingOfTheTypeArgument() {
    assertKeepsEncoding(
        "value".getBytes(java.nio.charset.StandardCharsets.UTF_8),
        "binary/plain",
        new TypeReference<OptionalPayload<byte[]>>() {},
        new TypeReference<OptionalPayloads<byte[]>>() {});
    assertKeepsEncoding(
        io.temporal.api.common.v1.WorkflowType.newBuilder().setName("value").build(),
        "json/protobuf",
        new TypeReference<OptionalPayload<io.temporal.api.common.v1.WorkflowType>>() {},
        new TypeReference<OptionalPayloads<io.temporal.api.common.v1.WorkflowType>>() {});
    assertKeepsEncoding(
        Collections.singletonMap("message", "completed"),
        "json/plain",
        new TypeReference<OptionalPayload<Map<String, String>>>() {},
        new TypeReference<OptionalPayloads<Map<String, String>>>() {});
  }

  private static <T> void assertKeepsEncoding(
      T value,
      String encoding,
      TypeReference<OptionalPayload<T>> singleType,
      TypeReference<OptionalPayloads<T>> pluralType) {
    Payload valuePayload = toPayload(value);
    assertEquals(encoding, valuePayload.getMetadataOrThrow("encoding").toStringUtf8());

    OptionalPayload<T> single =
        fromPayload(
            toPayload(
                io.temporal.api.sdk.v1.UserMetadata.newBuilder().setSummary(valuePayload).build()),
            singleType);
    assertValueEquals(value, single.getSummary());
    io.temporal.api.sdk.v1.UserMetadata singleWire =
        fromPayload(toPayload(single), io.temporal.api.sdk.v1.UserMetadata.class);
    assertEquals(encoding, singleWire.getSummary().getMetadataOrThrow("encoding").toStringUtf8());

    OptionalPayloads<T> plural =
        fromPayload(
            toPayload(
                io.temporal.api.failure.v1.CanceledFailureInfo.newBuilder()
                    .setDetails(Payloads.newBuilder().addPayloads(valuePayload))
                    .build()),
            pluralType);
    assertValueEquals(value, plural.getDetails());
    io.temporal.api.failure.v1.CanceledFailureInfo pluralWire =
        fromPayload(toPayload(plural), io.temporal.api.failure.v1.CanceledFailureInfo.class);
    assertEquals(1, pluralWire.getDetails().getPayloadsCount());
    assertEquals(
        encoding,
        pluralWire.getDetails().getPayloads(0).getMetadataOrThrow("encoding").toStringUtf8());
  }

  private static void assertValueEquals(Object expected, Object actual) {
    if (expected instanceof byte[]) {
      assertArrayEquals((byte[]) expected, (byte[]) actual);
    } else {
      assertEquals(expected, actual);
    }
  }
}
