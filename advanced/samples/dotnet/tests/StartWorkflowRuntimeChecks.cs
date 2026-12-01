using System;
using System.Collections.Generic;
using System.Threading;
using System.Threading.Tasks;
using NexusRpc;
using NexusRpc.Handlers;
using Temporalio.Client;
using Temporalio.Testing;
using Temporalio.Worker;
using Temporalio.Workflows;
using StartWorkflowExample = Nexgen.StartWorkflowService;
using Xunit;

namespace Nexgen.DotNetExamples.Tests
{

    public class StartWorkflowRuntimeChecks
    {
        [Workflow]
        public class SignalWithStartCallerWorkflow
        {
            [WorkflowRun]
            public async Task<bool?> RunAsync()
            {
                var result = await StartWorkflowExample.Operations.SignalWithStartAsync(
                    new StartWorkflowExample.SignalWithStartOptions(
                        new StartWorkflowExample.WorkflowExecution("workflow-id")));
                return result.Started;
            }
        }

        [Theory]
        [InlineData(true)]
        [InlineData(false)]
        public async Task SignalWithStartReportsStarted(bool started)
        {
            await using var env = await WorkflowEnvironment.StartLocalAsync(new());
            var taskQueue = Guid.NewGuid().ToString();
            var workerOptions = new TemporalWorkerOptions(taskQueue)
                .AddWorkflow<SignalWithStartCallerWorkflow>()
                .AddNexusService(StartWorkflowServiceHandler(started));
            using var worker = new TemporalWorker(env.Client, workerOptions);

            var result = await worker.ExecuteAsync(async () =>
            {
                var endpoint = await env.CreateNexusEndpointAsync("temporal-system", taskQueue);
                try
                {
                    return await env.Client.ExecuteWorkflowAsync(
                        (SignalWithStartCallerWorkflow workflow) => workflow.RunAsync(),
                        new WorkflowOptions(Guid.NewGuid().ToString(), taskQueue));
                }
                finally
                {
                    await env.DeleteNexusEndpointAsync(endpoint);
                }
            }, CancellationToken.None);

            Assert.Equal(started, result);
        }

        private static ServiceHandlerInstance StartWorkflowServiceHandler(bool started)
        {
            var definition = new ServiceDefinition(
                "StartWorkflowService",
                new[]
                {
                    new OperationDefinition(
                        "SignalWithStart",
                        typeof(StartWorkflowExample.CancelWorkflowRequest),
                        typeof(StartWorkflowExample.SignalResultResponse)),
                });
            var handlers = new Dictionary<string, IOperationHandler<object?, object?>>
            {
                ["SignalWithStart"] = OperationHandler.WrapAsGenericHandler(
                    OperationHandler.Sync<
                        StartWorkflowExample.CancelWorkflowRequest,
                        StartWorkflowExample.SignalResultResponse>(
                        (_ctx, _input) =>
                            new StartWorkflowExample.SignalResultResponse(started))),
            };
            return new ServiceHandlerInstance(definition, handlers);
        }
    }
}
