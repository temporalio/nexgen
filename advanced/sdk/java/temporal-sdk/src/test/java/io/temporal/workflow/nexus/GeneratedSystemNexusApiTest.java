package io.temporal.workflow.nexus;

import static org.junit.Assert.*;

import io.temporal.api.common.v1.Payload;
import io.temporal.api.common.v1.Payloads;
import io.temporal.api.common.v1.WorkflowType;
import io.temporal.api.workflowservice.v1.SignalWithStartWorkflowExecutionRequest;
import io.temporal.common.Experimental;
import io.temporal.payload.storage.StorageDriverWorkflowInfo;
import io.temporal.workflow.*;
import io.temporal.workflow.internal.SystemNexusOperations;
import java.lang.reflect.Method;
import java.lang.reflect.Modifier;
import org.junit.Test;

public class GeneratedSystemNexusApiTest {
  @Test
  public void experimentalMetadataMarksModelsOptionsAndAllPublicOverloads() {
    for (Class<?> type :
        new Class<?>[] {
          WorkflowOperations.class,
          SignalWithStartWorkflowOptions.class,
          SignalWithStartWorkflowRequest.class,
          SignalWithStartWorkflowResponse.class,
          SystemNexusWorkflowOutboundInterceptor.class,
          SystemNexusWorkflowOutboundInterceptor.Base.class,
          SystemNexusWorkflowOutboundInterceptor.Terminal.class
        }) {
      assertTrue(type.getName(), type.isAnnotationPresent(Experimental.class));
    }
    int overloads = 0;
    for (Method method : WorkflowOperations.class.getDeclaredMethods()) {
      if (Modifier.isPublic(method.getModifiers())
          && method.getName().equals("signalWithStartWorkflow")) {
        assertTrue(method.toString(), method.isAnnotationPresent(Experimental.class));
        overloads++;
      }
    }
    assertTrue(overloads > 1);
    SignalWithStartWorkflowOptions options =
        SignalWithStartWorkflowOptions.newBuilder().setWorkflowId("target").build();
    assertEquals(options, options.toBuilder().build());
    assertEquals(options.hashCode(), options.toBuilder().build().hashCode());
    assertTrue(options.toString().contains("target"));
  }

  @Test
  public void storageTargetUsesWireIdentityWithoutDecodingArguments() {
    SignalWithStartWorkflowExecutionRequest wire =
        SignalWithStartWorkflowExecutionRequest.newBuilder()
            .setNamespace("destination")
            .setWorkflowId("target")
            .setWorkflowType(WorkflowType.newBuilder().setName("Target"))
            .setInput(Payloads.newBuilder().addPayloads(Payload.getDefaultInstance()))
            .build();
    StorageDriverWorkflowInfo target =
        (StorageDriverWorkflowInfo)
            SystemNexusOperations.storageTarget(
                "temporal.api.workflowservice.v1.WorkflowService",
                "SignalWithStartWorkflowExecution",
                wire);
    assertEquals("destination", target.getNamespace());
    assertEquals("target", target.getId());
    assertEquals("Target", target.getType());
    assertNull(target.getRunId());
    assertNull(SystemNexusOperations.storageTarget("unknown", "unknown", wire));
  }
}
