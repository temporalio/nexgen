package io.temporal.workflow.nexus;

import static org.junit.Assert.*;

import java.net.URI;
import java.util.*;
import javax.tools.*;
import org.junit.Rule;
import org.junit.Test;
import org.junit.rules.TemporaryFolder;

/** Compiles public calls against the SDK's generated facade, including rejected calls. */
public class WorkflowOperationCompilerTest {
  @Rule public TemporaryFolder output = new TemporaryFolder();

  @Test
  public void typedOverloadsCheckArityAndArgumentTypes() throws Exception {
    for (int arity = 0; arity <= 7; arity++) {
      for (boolean procedure : new boolean[] {false, true}) {
        StringBuilder declaration =
            new StringBuilder(
                "@WorkflowInterface interface Target { @WorkflowMethod "
                    + (procedure ? "void" : "String")
                    + " run(");
        StringBuilder arguments = new StringBuilder();
        for (int i = 0; i < arity; i++) {
          if (i > 0) declaration.append(", ");
          declaration.append("String a").append(i);
          arguments.append("\"arg\", ");
        }
        declaration.append(
            "); @SignalMethod void signal(String value);" + " @SignalMethod void signalZero(); }");
        check(
            declaration.toString(),
            "Target t=null; Workflow.signalWithStartWorkflow(t::run, "
                + arguments
                + "t::signal, \"signal\", options);",
            arity <= 6);
        check(
            declaration.toString(),
            "Target t=null; Workflow.signalWithStartWorkflow(t::run, "
                + arguments
                + "t::signalZero, options);",
            arity <= 6);
        if (arity > 0 && arity <= 6) {
          check(
              declaration.toString(),
              "Target t=null; Workflow.signalWithStartWorkflow(t::run, 42, "
                  + arguments.substring("\"arg\", ".length())
                  + "t::signal, \"signal\", options);",
              false);
        }
      }
    }
    check(
        "",
        "Workflow.signalWithStartWorkflow(\"Target\", new Object[]{1,2,3,4,5,6,7},"
            + "\"signal\", new Object[]{1,2}, options);",
        true);
    check(
        "",
        "Workflow.signalWithStartWorkflow(\"Target\", new Object[0],"
            + "\"signal\", new Object[0]);",
        false);
    check("", "SignalWithStartWorkflowOptions.newBuilder().setArgs(\"input\");", false);
    check("", "SignalWithStartWorkflowOptions.newBuilder().setSignalArgs(\"input\");", false);
  }

  @Test
  public void rejectsMismatchedCallableTypesAndMissingOptions() throws Exception {
    String target =
        "@WorkflowInterface interface Target { @WorkflowMethod String run(String input);"
            + "@SignalMethod void signal(String input);"
            + "@SignalMethod void signalTwo(String a, String b); }";
    for (String call :
        new String[] {
          "t::run, t::signal, \"signal\", options",
          "t::run, \"input\", \"extra\", t::signal, \"signal\", options",
          "t::run, \"input\", t::signal, options",
          "t::run, \"input\", t::signal, \"signal\", \"extra\", options",
          "t::run, \"input\", t::signal, 42, options",
          "t::run, \"input\", t::signalTwo, \"a\", \"b\", options",
          "t::run, \"input\", t::signal, \"signal\"",
          "t::run, \"input\", \"id\", \"queue\", t::signal, \"signal\", options"
        }) {
      check(target, "Target t=null; Workflow.signalWithStartWorkflow(" + call + ");", false);
    }
    check(
        target,
        "Target t=null; Workflow.<String, String, String>signalWithStartWorkflow("
            + "t::run, \"input\", t::signal, \"signal\", options);",
        true);
    check(
        target,
        "Target t=null; Workflow.<String, String, Integer>signalWithStartWorkflow("
            + "t::run, \"input\", t::signal, \"signal\", options);",
        false);
    String generic =
        "@WorkflowInterface interface Target { @WorkflowMethod java.util.List<Integer> "
            + "run(java.util.List<String> input); @SignalMethod void "
            + "signal(java.util.Map<String, Integer> input); }";
    check(
        generic,
        "Target t=null; Workflow.signalWithStartWorkflow(t::run,"
            + "java.util.Collections.singletonList(\"input\"), t::signal,"
            + "java.util.Collections.singletonMap(\"key\", 1), options);",
        true);
    check(
        generic,
        "Target t=null; Workflow.signalWithStartWorkflow(t::run,"
            + "java.util.Collections.singletonList(42), t::signal,"
            + "java.util.Collections.singletonMap(\"key\", 1), options);",
        false);
    check(
        generic,
        "Target t=null; Workflow.signalWithStartWorkflow(t::run,"
            + "java.util.Collections.singletonList(\"input\"), t::signal,"
            + "java.util.Collections.singletonMap(\"key\", \"bad\"), options);",
        false);
  }

  private void check(String declarations, String call, boolean expected) throws Exception {
    JavaCompiler compiler = ToolProvider.getSystemJavaCompiler();
    assertNotNull("Compiler tests require a JDK", compiler);
    String code =
        "import io.temporal.workflow.*; public class CompilerCase {"
            + declarations
            + " void check() { SignalWithStartWorkflowOptions options ="
            + "SignalWithStartWorkflowOptions.newBuilder().setWorkflowId(\"id\").build();"
            + call
            + "} }";
    JavaFileObject source =
        new SimpleJavaFileObject(
            URI.create("string:///CompilerCase.java"), JavaFileObject.Kind.SOURCE) {
          @Override
          public CharSequence getCharContent(boolean ignored) {
            return code;
          }
        };
    DiagnosticCollector<JavaFileObject> diagnostics = new DiagnosticCollector<>();
    try (StandardJavaFileManager files = compiler.getStandardFileManager(diagnostics, null, null)) {
      boolean compiled =
          compiler
              .getTask(
                  null,
                  files,
                  diagnostics,
                  Arrays.asList(
                      "-proc:none",
                      "--release",
                      "8",
                      "-classpath",
                      compilerClasspath(),
                      "-d",
                      output.getRoot().toString()),
                  null,
                  Collections.singletonList(source))
              .call();
      assertEquals(call + ": " + diagnostics.getDiagnostics(), expected, compiled);
    }
  }

  private static String compilerClasspath() throws Exception {
    List<String> paths = new ArrayList<>();
    paths.add(System.getProperty("java.class.path"));
    for (ClassLoader loader = WorkflowOperationCompilerTest.class.getClassLoader();
        loader != null;
        loader = loader.getParent()) {
      if (loader instanceof java.net.URLClassLoader) {
        for (java.net.URL url : ((java.net.URLClassLoader) loader).getURLs()) {
          paths.add(new java.io.File(url.toURI()).getPath());
        }
      }
    }
    return String.join(java.io.File.pathSeparator, paths);
  }
}
