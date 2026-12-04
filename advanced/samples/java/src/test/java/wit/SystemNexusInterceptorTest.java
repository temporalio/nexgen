package wit;

import static org.junit.jupiter.api.Assertions.*;

import io.temporal.common.interceptors.WorkflowOutboundCallsInterceptor.ExecuteNexusOperationInput;
import io.temporal.common.interceptors.WorkflowOutboundCallsInterceptor.ExecuteNexusOperationOutput;
import io.temporal.workflow.NexusOperationOptions;
import java.util.*;
import org.junit.jupiter.api.Test;
import wit.multioperationservice.*;
import wit.multioperationservice.internal.SystemNexusOperations;

class SystemNexusInterceptorTest {
  @Test
  void registryDispatchesEachTypedHookAndBypassesOrdinaryNexus() {
    List<String> calls = new ArrayList<>();
    ExecuteNexusOperationOutput<Response> output = new ExecuteNexusOperationOutput<>(null, null);
    SystemNexusWorkflowOutboundInterceptor terminal =
        new SystemNexusWorkflowOutboundInterceptor.Terminal() {
          @Override
          @SuppressWarnings("unchecked")
          protected <R> ExecuteNexusOperationOutput<R> executeSystemNexusOperation(
              ExecuteNexusOperationInput<R> input) {
            calls.add(input.getOperation());
            return (ExecuteNexusOperationOutput<R>) output;
          }

          public <R> ExecuteNexusOperationOutput<R> executeNexusOperation(
              ExecuteNexusOperationInput<R> input) {
            fail("System operations must bypass ordinary Nexus hooks");
            return null;
          }
        };
    SystemNexusWorkflowOutboundInterceptor forwarding =
        new SystemNexusWorkflowOutboundInterceptor.Base() {
          @Override
          protected SystemNexusWorkflowOutboundInterceptor nextSystemNexusInterceptor() {
            return terminal;
          }
        };
    assertSame(output, SystemNexusOperations.execute(forwarding, input("FirstOperation")));
    assertSame(output, SystemNexusOperations.execute(forwarding, input("SecondOperation")));
    assertEquals(Arrays.asList("FirstOperation", "SecondOperation"), calls);
    assertThrows(
        IllegalArgumentException.class,
        () -> SystemNexusOperations.execute(forwarding, input("Unknown")));
    assertNull(SystemNexusOperations.storageTarget("unknown", "unknown", new Object()));
  }

  private static ExecuteNexusOperationInput<Response> input(String operation) {
    return new ExecuteNexusOperationInput<>(
        "__temporal_system",
        "InterceptorService",
        operation,
        Response.class,
        Response.class,
        Request.newBuilder().setId("id").build(),
        NexusOperationOptions.newBuilder().build(),
        Collections.emptyMap());
  }
}
