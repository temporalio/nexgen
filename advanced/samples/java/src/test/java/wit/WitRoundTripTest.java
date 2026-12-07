package wit;

import static org.junit.jupiter.api.Assertions.*;

import io.temporal.common.converter.DefaultDataConverter;
import java.util.*;
import org.junit.jupiter.api.Test;
import wit.typeshowcase.*;

class WitRoundTripTest {
  @Test
  void responseFieldsWithoutPresenceKeepTheirZeroValues() {
    wit.startworkflow.SignalResultResponse response =
        wit.startworkflow.SignalResultResponse.fromProto(
            io.temporal.api.workflowservice.v1.SignalWithStartWorkflowExecutionResponse
                .getDefaultInstance(),
            DefaultDataConverter.STANDARD_INSTANCE,
            wit.startworkflow.SignalResultResponse.class);
    assertEquals(Boolean.FALSE, response.getStarted());
    assertEquals(
        Boolean.FALSE, wit.startworkflow.SignalResultResponse.newBuilder().build().getStarted());
  }

  @Test
  void copyBuildersPreserveNestedFieldsWhenSettingFlattenedValues() {
    wit.defaults.Request original =
        wit.defaults.Request.newBuilder().setAttempts(3).setSummary("summary").build();
    wit.defaults.Request copy = original.toBuilder().setAttempts(4).setDetails("details").build();
    assertEquals(Integer.valueOf(3), original.getAttempts());
    assertEquals(Integer.valueOf(4), copy.getAttempts());
    assertEquals("summary", copy.getMetadata().getSummary());
    assertEquals("details", copy.getMetadata().getDetails());
  }

  @Test
  void functionReferencesSupportTypedCallbacksAndNames() {
    wit.functionexecution.ExecuteNamedFunctionRequest callback =
        wit.functionexecution.ExecuteNamedFunctionRequest.newBuilder()
            .setFunctionCall((name, enabled) -> name + enabled)
            .setName("name")
            .setEnabled(true)
            .build();
    assertEquals("nametrue", callback.getFunction().getCallable().apply("name", true));
    assertEquals(
        "named", callback.toBuilder().setFunctionName("named").build().getFunction().getName());
  }

  @Test
  void resourceValuesCanBeDecodedFromJson() {
    wit.userservice.User value = new wit.userservice.User("id", "email", "endpoint");
    wit.userservice.User decoded =
        DefaultDataConverter.STANDARD_INSTANCE.fromPayload(
            DefaultDataConverter.STANDARD_INSTANCE.toPayload(value).get(),
            wit.userservice.User.class,
            wit.userservice.User.class);
    assertEquals("id", decoded.getUserId());
    assertEquals("email", decoded.getEmail());
  }

  @Test
  void jsonModelsRoundTripVariantsResultsFlagsTuplesAndCollections() {
    UserProfile profile =
        UserProfile.newBuilder()
            .setTags(Arrays.asList("one", "two"))
            .setMetadata(Collections.singletonMap("key", "value"))
            .setCapabilities(EnumSet.of(UserCapability.READ_PROFILE))
            .setSyncState(wit.typeshowcase.NexgenRuntime.Result.ok("ready"))
            .setNotificationTarget(NotificationTarget.email("a@example.com"))
            .setAddress(
                PostalAddress.newBuilder()
                    .setStreet("street")
                    .setCity("city")
                    .setCountry("country")
                    .setCoordinates(new wit.typeshowcase.NexgenRuntime.Tuple2<>(1.0, 2.0))
                    .build())
            .build();
    UserProfile decoded =
        DefaultDataConverter.STANDARD_INSTANCE.fromPayload(
            DefaultDataConverter.STANDARD_INSTANCE.toPayload(profile).get(),
            UserProfile.class,
            UserProfile.class);
    assertEquals(profile.getTags(), decoded.getTags());
    assertEquals(profile.getMetadata(), decoded.getMetadata());
    assertEquals(profile.getCapabilities(), decoded.getCapabilities());
    assertEquals("ready", decoded.getSyncState().getOk());
    assertEquals("a@example.com", decoded.getNotificationTarget().getValue());
    assertEquals(1.0, decoded.getAddress().getCoordinates().item0);
  }
}
