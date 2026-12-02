using System;
using System.Collections.Generic;
using System.Threading.Tasks;
using Temporalio.Workflows;
using Xunit;

namespace Nexgen.DotNetExamples.Tests
{
    public class SystemNexusSchedulingChecks
    {
        [Fact]
        public async Task TerminalSchedulesTheTypedRequestDirectly()
        {
            var instance = new Temporalio.Worker.WorkflowInstance();
            var request = new StartWorkflowRequest(
                "workflow", "workflow-id", "task-queue", "namespace");

            await instance.StartAsync<StartWorkflowResult>(
                "WorkflowHandleService", "StartWorkflow", request);

            var scheduled = Assert.Single(instance.Scheduled);
            Assert.Equal("WorkflowHandleService", scheduled.Service);
            Assert.Equal("StartWorkflow", scheduled.OperationName);
            Assert.Same(request, scheduled.Request);
            Assert.Equal(typeof(StartWorkflowResult), scheduled.ResultType);
        }
    }
}

namespace Temporalio.Worker.Interceptors
{
    // Published SDKs do not expose the private integration members used by this partial.
    public partial class WorkflowOutboundInterceptor
    {
        protected WorkflowOutboundInterceptor Next => throw new NotSupportedException(
            "Terminal scheduling must not enter another interceptor chain.");
    }
}

namespace Temporalio.Worker
{
    internal partial class WorkflowInstance
    {
        private readonly Lazy<Interceptors.WorkflowOutboundInterceptor> outbound;

        public WorkflowInstance() => outbound = new(() => new OutboundImpl(this));

        public List<(string Service, string OperationName, object? Request, Type ResultType)>
            Scheduled { get; } = new();

        public Task<NexusWorkflowOperationHandle<TResult>> StartAsync<TResult>(
            string service, string operationName, object? request) =>
            StartSystemNexusOperationAsync<TResult>(service, operationName, request);

        private Task<NexusWorkflowOperationHandle<TResult>> ScheduleSystemNexusOperationAsync<TResult>(
            string service, string operationName, object? request)
        {
            Scheduled.Add((service, operationName, request, typeof(TResult)));
            return Task.FromResult<NexusWorkflowOperationHandle<TResult>>(null!);
        }

        internal partial class OutboundImpl : Interceptors.WorkflowOutboundInterceptor
        {
            private readonly WorkflowInstance instance;

            public OutboundImpl(WorkflowInstance instance) => this.instance = instance;
        }
    }
}
